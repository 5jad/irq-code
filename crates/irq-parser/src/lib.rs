//! Structural parser for the first IRQ subset.
//! Expression parsing is provided for the MVP expression subset.

#![forbid(unsafe_code)]

/// `dec` literals are read with the runtime's own parser.
#[allow(dead_code, clippy::all)]
mod dec {
    include!("../../irq-codegen-rust/src/dec_runtime.rs");
}

use irq_ast::{BinaryOp, Expression, Module, UnaryOp};
#[cfg(test)]
use irq_ast::{Statement, Stmt};
use irq_diagnostics::codes;
use irq_lexer::{Token, TokenKind};

pub const MAX_EXPRESSION_DEPTH: usize = 128;
pub const MAX_BLOCK_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub code: &'static str,
    pub line: usize,
    pub message: String,
    pub span: Option<irq_lexer::Span>,
}

/// Parse one expression with explicit precedence and associativity.
pub fn parse_expression(source: &str) -> Result<Expression, ParseError> {
    let tokens = irq_lexer::lex(source).map_err(|e| ParseError {
        code: e.code,
        line: e.span.line,
        message: e.message,
        span: Some(e.span),
    })?;
    let mut p = ExprParser {
        source,
        tokens,
        pos: 0,
        depth: 0,
        spans: Vec::new(),
    };
    let expr = p.expression(0)?;
    if !matches!(p.peek(), TokenKind::Eof | TokenKind::Newline) {
        return Err(p.err(trailing_token_message(p.peek())));
    }
    Ok(expr)
}

/// Explains a token left after a complete expression, naming the IRQ spelling of
/// what other languages write there.
pub(crate) fn trailing_token_message(kind: &TokenKind) -> &'static str {
    match kind {
        TokenKind::LBracket => {
            "indexing with `[...]` does not exist; use `get(xs, i)` for a list or `lookup(m, k)` for a map"
        }
        TokenKind::Amp => "`&&` does not exist; write `and`",
        TokenKind::Pipe => "`||` does not exist; write `or`",
        _ => "unexpected token after expression",
    }
}

pub(crate) struct ExprParser<'a> {
    pub(crate) source: &'a str,
    pub(crate) tokens: Vec<Token>,
    pub(crate) pos: usize,
    pub(crate) depth: usize,
    /// Byte ranges of the expression nodes built so far, in post-order (children
    /// before their parent, left to right), matching `irq_ast::post_order`.
    pub(crate) spans: Vec<(usize, usize)>,
}
impl ExprParser<'_> {
    /// Records a node that starts at byte `start` and ends at the last taken token.
    fn mark(&mut self, start: usize) {
        let end = self.tokens[self.pos.saturating_sub(1)].span.end;
        self.spans.push((start, end));
    }
    fn peek(&self) -> &TokenKind {
        &self.tokens[self.pos].kind
    }
    fn take(&mut self) -> TokenKind {
        let t = self.tokens[self.pos].kind.clone();
        if !matches!(t, TokenKind::Eof) {
            self.pos += 1;
        }
        t
    }
    fn err(&self, message: &str) -> ParseError {
        ParseError {
            code: codes::EXPRESSION_ERROR,
            line: self.tokens[self.pos.min(self.tokens.len() - 1)].span.line,
            message: message.into(),
            span: Some(self.tokens[self.pos.min(self.tokens.len() - 1)].span),
        }
    }
    fn expression(&mut self, min_bp: u8) -> Result<Expression, ParseError> {
        if self.depth >= MAX_EXPRESSION_DEPTH {
            return Err(ParseError {
                code: codes::NESTING_LIMIT,
                line: self.tokens[self.pos.min(self.tokens.len() - 1)].span.line,
                message: format!(
                    "expression nesting exceeds the {MAX_EXPRESSION_DEPTH} level limit"
                ),
                span: Some(self.tokens[self.pos.min(self.tokens.len() - 1)].span),
            });
        }
        self.depth += 1;
        let result = self.expression_inner(min_bp);
        self.depth -= 1;
        result
    }

    fn expression_inner(&mut self, min_bp: u8) -> Result<Expression, ParseError> {
        let start = self.tokens[self.pos].span.start;
        // A parenthesized expression is its inner node, already recorded.
        let mut parenthesized = false;
        let mut lhs = match self.take() {
            TokenKind::Number(n) => Expression::Integer(
                n.parse()
                    .map_err(|_| self.err("integer literal is out of range"))?,
            ),
            TokenKind::Decimal(text) => self.decimal(&text)?,
            TokenKind::Ident(ref n) if n == "true" => Expression::Boolean(true),
            TokenKind::Ident(ref n) if n == "false" => Expression::Boolean(false),
            TokenKind::String(value) => Expression::String(value),
            TokenKind::Ident(ref n) if n == "not" => Expression::Unary {
                op: UnaryOp::Not,
                value: Box::new(self.expression(11)?),
            },
            TokenKind::Ident(ref n) if n == "try" => {
                Expression::Try(Box::new(self.expression(11)?))
            }
            TokenKind::Ident(ref n) if n == "ok" && matches!(self.peek(), TokenKind::LParen) => {
                Expression::Ok(Box::new(self.wrapped("ok")?))
            }
            TokenKind::Ident(ref n) if n == "some" && matches!(self.peek(), TokenKind::LParen) => {
                Expression::Some(Box::new(self.wrapped("some")?))
            }
            TokenKind::Ident(ref n) if n == "none" => Expression::None,
            TokenKind::Ident(ref n) if n == "err" && matches!(self.peek(), TokenKind::LParen) => {
                self.err_value()?
            }
            TokenKind::Ident(ref n) if is_reserved(n) => return Err(self.reserved(n)),
            // `x => body`: a closure's parameter and its one-expression body.
            TokenKind::Ident(param) if matches!(self.peek(), TokenKind::FatArrow) => {
                self.lambda(param)?
            }
            TokenKind::Ident(n) => Expression::Name(n),
            TokenKind::Minus => Expression::Unary {
                op: UnaryOp::Negate,
                value: Box::new(self.expression(11)?),
            },
            TokenKind::LBracket => self.list_literal()?,
            TokenKind::LBrace => self.map_literal()?,
            TokenKind::LParen => {
                if matches!(self.peek(), TokenKind::RParen) {
                    // `()` is one word: no space inside.
                    let open = &self.tokens[self.pos - 1];
                    let close = &self.tokens[self.pos];
                    if open.span.end != close.span.start {
                        return Err(self.err("the unit value is written `()`, without a space"));
                    }
                    self.take();
                    self.mark(start);
                    return Ok(Expression::Unit);
                }
                let e = self.expression(0)?;
                if !matches!(self.take(), TokenKind::RParen) {
                    return Err(self.err("expected `)`"));
                }
                parenthesized = true;
                e
            }
            _ => return Err(self.err("expected expression")),
        };
        if !parenthesized {
            self.mark(start);
        }
        let mut comparison_seen = false;
        loop {
            if matches!(self.peek(), TokenKind::Dot) {
                self.take();
                let TokenKind::Ident(field) = self.take() else {
                    return Err(self.err("expected a field name after `.`"));
                };
                lhs = Expression::Field {
                    value: Box::new(lhs),
                    field,
                };
                self.mark(start);
                continue;
            }
            if matches!(self.peek(), TokenKind::LParen) {
                // `f(...)` or a qualified `module.f(...)`.
                // The callee's `Name` (and `Field`) nodes become part of the call.
                let consumed = if matches!(lhs, Expression::Field { .. }) {
                    2
                } else {
                    1
                };
                let kept = self.spans.len().saturating_sub(consumed);
                self.spans.truncate(kept);
                let callee = match lhs {
                    Expression::Name(callee) => callee,
                    Expression::Field { value, field } => match *value {
                        Expression::Name(module) => format!("{module}.{field}"),
                        _ => {
                            return Err(
                                self.err("only a named function can be called in this subset")
                            );
                        }
                    },
                    _ => {
                        return Err(self.err("only a named function can be called in this subset"));
                    }
                };
                self.take();
                let (arguments, named) = self.call_arguments()?;
                lhs = if named.is_empty() {
                    Expression::Call { callee, arguments }
                } else {
                    Expression::Construct {
                        name: callee,
                        fields: named,
                    }
                };
                self.mark(start);
                continue;
            }
            let (op, l, r) = match self.peek() {
                TokenKind::Ident(s) if s == "or" => (BinaryOp::Or, 1, 2),
                TokenKind::Ident(s) if s == "and" => (BinaryOp::And, 3, 4),
                TokenKind::EqEq => (BinaryOp::Equal, 5, 6),
                TokenKind::NotEq => (BinaryOp::NotEqual, 5, 6),
                TokenKind::Lt => (BinaryOp::Less, 5, 6),
                TokenKind::Le => (BinaryOp::LessEqual, 5, 6),
                TokenKind::Gt => (BinaryOp::Greater, 5, 6),
                TokenKind::Ge => (BinaryOp::GreaterEqual, 5, 6),
                TokenKind::Plus => (BinaryOp::Add, 7, 8),
                TokenKind::Minus => (BinaryOp::Subtract, 7, 8),
                TokenKind::Star => (BinaryOp::Multiply, 9, 10),
                TokenKind::Slash => (BinaryOp::Divide, 9, 10),
                TokenKind::Percent => (BinaryOp::Remainder, 9, 10),
                _ => break,
            };
            if matches!(op, BinaryOp::And | BinaryOp::Or) {
                let current = self.tokens[self.pos].span;
                let previous = self.tokens[self.pos - 1].span;
                let next = self.tokens[self.pos + 1].span;
                self.require_spaces(
                    previous.end,
                    current.start,
                    "expected a space before logical operator",
                )?;
                self.require_spaces(
                    current.end,
                    next.start,
                    "expected a space after logical operator",
                )?;
            }
            if matches!(
                op,
                BinaryOp::Equal
                    | BinaryOp::NotEqual
                    | BinaryOp::Less
                    | BinaryOp::LessEqual
                    | BinaryOp::Greater
                    | BinaryOp::GreaterEqual
            ) {
                if comparison_seen {
                    return Err(self.err("chained comparisons are not allowed; add parentheses"));
                }
                comparison_seen = true;
            }
            if l < min_bp {
                break;
            }
            self.take();
            let rhs = self.expression(r)?;
            lhs = Expression::Binary {
                left: Box::new(lhs),
                op,
                right: Box::new(rhs),
            };
            self.mark(start);
        }
        Ok(lhs)
    }

    // The branches below are their own functions, so the frame of `expression_inner`
    // (one per nesting level) stays small: deep nesting must hit the depth limit, not
    // the thread's stack.
    #[inline(never)]
    fn decimal(&self, text: &str) -> Result<Expression, ParseError> {
        // What a `dec` cannot hold is an `f64` literal; the checker says so
        // when one is used as a `dec`.
        let digits = text.split_once('.').map_or(0, |(_, p)| p.len());
        if text.contains(['e', 'E']) || digits > 6 {
            return Ok(Expression::Float(text.to_owned()));
        }
        Ok(match dec::__rt_dec_parse(text) {
            Some(value) => Expression::Decimal(value),
            None => Expression::Float(text.to_owned()),
        })
    }

    /// The value inside `ok(...)` or `some(...)`, after the word.
    #[inline(never)]
    fn wrapped(&mut self, word: &str) -> Result<Expression, ParseError> {
        self.take();
        let value = self.expression(0)?;
        if !matches!(self.take(), TokenKind::RParen) {
            return Err(self.err(&format!("expected `)` after `{word}(value`")));
        }
        Ok(value)
    }

    /// `err(Name)` or `err(Name, message)`, after the word.
    #[inline(never)]
    fn err_value(&mut self) -> Result<Expression, ParseError> {
        self.take();
        let tag = match self.take() {
            TokenKind::Ident(tag) if valid_ident(&tag) => tag,
            _ => return Err(self.err("expected an error name inside `err(...)`")),
        };
        // `err(Name, message)`: a `str` that says what went wrong.
        let message = if matches!(self.peek(), TokenKind::Comma) {
            let comma = self.tokens[self.pos].span;
            self.take();
            let next = self.tokens[self.pos].span;
            self.require_spaces(comma.end, next.start, "expected a space after `,`")?;
            Some(Box::new(self.expression(0)?))
        } else {
            None
        };
        if !matches!(self.take(), TokenKind::RParen) {
            return Err(self.err("expected `)` after `err(Name` or `err(Name, message`"));
        }
        Ok(Expression::Err(tag, message))
    }

    #[inline(never)]
    fn reserved(&self, word: &str) -> ParseError {
        self.err(&format!("reserved word `{word}` cannot be used as a name"))
    }

    /// `param => body`, with the `=>` next.
    #[inline(never)]
    fn lambda(&mut self, param: String) -> Result<Expression, ParseError> {
        if !valid_ident(&param) {
            return Err(self.err(&format!("`{param}` is not a valid parameter name")));
        }
        self.take();
        Ok(Expression::Lambda {
            param,
            body: Box::new(self.expression(0)?),
        })
    }

    #[inline(never)]
    fn list_literal(&mut self) -> Result<Expression, ParseError> {
        let mut elements = Vec::new();
        if !matches!(self.peek(), TokenKind::RBracket) {
            loop {
                elements.push(self.expression(0)?);
                if matches!(self.peek(), TokenKind::Comma) {
                    let comma = self.tokens[self.pos].span;
                    self.take();
                    let next = self.tokens[self.pos].span;
                    self.require_spaces(comma.end, next.start, "expected a space after `,`")?;
                    continue;
                }
                break;
            }
        }
        if !matches!(self.take(), TokenKind::RBracket) {
            return Err(self.err("expected `]` to close the list"));
        }
        Ok(Expression::List(elements))
    }

    #[inline(never)]
    fn map_literal(&mut self) -> Result<Expression, ParseError> {
        let mut entries = Vec::new();
        if !matches!(self.peek(), TokenKind::RBrace) {
            loop {
                let key = self.expression(0)?;
                if !matches!(self.peek(), TokenKind::Colon) {
                    return Err(self.err("a map entry is written `key: value`"));
                }
                let colon = self.tokens[self.pos].span;
                if self.tokens[self.pos - 1].span.end != colon.start {
                    return Err(self.err("write `key: value` with no space before `:`"));
                }
                self.take();
                let next = self.tokens[self.pos].span;
                self.require_spaces(colon.end, next.start, "expected a space after `:`")?;
                let value = self.expression(0)?;
                entries.push((key, value));
                if matches!(self.peek(), TokenKind::Comma) {
                    let comma = self.tokens[self.pos].span;
                    self.take();
                    let next = self.tokens[self.pos].span;
                    self.require_spaces(comma.end, next.start, "expected a space after `,`")?;
                    continue;
                }
                break;
            }
        }
        if !matches!(self.take(), TokenKind::RBrace) {
            return Err(self.err("expected `}` to close the map"));
        }
        Ok(Expression::Map(entries))
    }

    /// The arguments of a call after its `(`, through the `)`: positional, or all
    /// `name: value`.
    #[inline(never)]
    #[allow(clippy::type_complexity)]
    fn call_arguments(
        &mut self,
    ) -> Result<(Vec<Expression>, Vec<(String, Expression)>), ParseError> {
        let mut arguments = Vec::new();
        let mut named: Vec<(String, Expression)> = Vec::new();
        if !matches!(self.peek(), TokenKind::RParen) {
            loop {
                // `name: value` arguments construct a struct value.
                let is_named = matches!(self.peek(), TokenKind::Ident(_))
                    && matches!(
                        self.tokens.get(self.pos + 1).map(|t| &t.kind),
                        Some(TokenKind::Colon)
                    );
                if is_named {
                    let TokenKind::Ident(field) = self.take() else {
                        unreachable!("checked above")
                    };
                    let colon = self.tokens[self.pos].span;
                    self.take();
                    let next = self.tokens[self.pos].span;
                    self.require_spaces(colon.end, next.start, "expected a space after `:`")?;
                    named.push((field, self.expression(0)?));
                } else {
                    arguments.push(self.expression(0)?);
                }
                if !named.is_empty() && !arguments.is_empty() {
                    return Err(self.err(
                        "use either all `name: value` arguments (to build a struct) or none",
                    ));
                }
                if matches!(self.peek(), TokenKind::Comma) {
                    let comma = self.tokens[self.pos].span;
                    self.take();
                    let next = self.tokens[self.pos].span;
                    self.require_spaces(comma.end, next.start, "expected a space after `,`")?;
                    continue;
                }
                break;
            }
        }
        if !matches!(self.take(), TokenKind::RParen) {
            return Err(self.err("expected `)` after function arguments"));
        }
        Ok((arguments, named))
    }

    fn require_spaces(&self, start: usize, end: usize, message: &str) -> Result<(), ParseError> {
        if start < end
            && self
                .source
                .get(start..end)
                .is_some_and(|gap| gap.chars().all(|ch| ch == ' '))
        {
            Ok(())
        } else {
            Err(self.err(message))
        }
    }
}

mod aliases;
mod consts;
mod format;
#[cfg(test)]
mod legacy;
mod structure;

pub use format::{format_source, format_unit};

/// Parses a module and returns every independent syntax error (in source order).
pub fn parse_all(source: &str) -> Result<Module, Vec<ParseError>> {
    structure::parse_all(source).map_err(|errors| {
        errors
            .into_iter()
            .map(|mut parse_error| {
                if parse_error.span.is_none() {
                    parse_error.span = Some(line_span(source, parse_error.line));
                }
                parse_error
            })
            .collect()
    })
}

/// Parses a web feature file (no `mod` line; `name` comes from its folder),
/// returning every independent syntax error.
pub fn parse_unit(source: &str, name: &str) -> Result<Module, Vec<ParseError>> {
    structure::parse_unit(source, name).map_err(|errors| {
        errors
            .into_iter()
            .map(|mut parse_error| {
                if parse_error.span.is_none() {
                    parse_error.span = Some(line_span(source, parse_error.line));
                }
                parse_error
            })
            .collect()
    })
}

pub fn parse(source: &str) -> Result<Module, ParseError> {
    structure::parse(source).map_err(|mut parse_error| {
        if parse_error.span.is_none() {
            parse_error.span = Some(line_span(source, parse_error.line));
        }
        parse_error
    })
}

pub(crate) fn line_span(source: &str, target_line: usize) -> irq_lexer::Span {
    let mut offset = 0usize;
    for (index, segment) in source.split_inclusive('\n').enumerate() {
        if index + 1 == target_line {
            let mut end = offset + segment.len();
            if segment.ends_with('\n') {
                end -= 1;
                if end > offset && source.as_bytes()[end - 1] == b'\r' {
                    end -= 1;
                }
            }
            return irq_lexer::Span {
                start: offset,
                end,
                line: target_line,
                column: 1,
            };
        }
        offset += segment.len();
    }
    irq_lexer::Span {
        start: source.len(),
        end: source.len(),
        line: target_line,
        column: 1,
    }
}

pub(crate) fn valid_ident(s: &str) -> bool {
    let mut c = s.chars();
    matches!(c.next(), Some(x) if x.is_ascii_alphabetic() || x == '_')
        && c.all(|x| x.is_ascii_alphanumeric() || x == '_')
        && !is_reserved(s)
}

/// A struct or enum field name: any identifier, reserved words included
/// (`body`, `type`, `match`), so JSON names fit. A field is only ever read after
/// `.` or written before `:`, where no keyword can stand.
pub(crate) fn valid_field_name(s: &str) -> bool {
    let mut c = s.chars();
    matches!(c.next(), Some(x) if x.is_ascii_alphabetic() || x == '_')
        && c.all(|x| x.is_ascii_alphanumeric() || x == '_')
}

pub(crate) fn is_reserved(s: &str) -> bool {
    matches!(
        s,
        "mod"
            | "pub"
            | "fn"
            | "reads"
            | "writes"
            | "requires"
            | "ensures"
            | "body"
            | "none"
            | "let"
            | "mut"
            | "if"
            | "else"
            | "while"
            | "return"
            | "or"
            | "and"
            | "not"
            | "true"
            | "false"
            | "i32"
            | "u32"
            | "i64"
            | "u64"
            | "bool"
            | "str"
            | "Result"
            | "use"
            | "const"
            | "struct"
            | "enum"
            | "errdef"
            | "test"
            | "for"
            | "break"
            | "old"
            | "null"
            | "opt"
            | "some"
            | "match"
            | "try"
            | "ok"
            | "err"
    )
}

pub(crate) fn error(line: usize, message: &str) -> ParseError {
    ParseError {
        code: codes::PARSE_ERROR,
        line,
        message: message.to_owned(),
        span: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(body: &[Stmt]) -> Vec<&Statement> {
        body.iter().map(|stmt| &stmt.kind).collect()
    }

    #[test]
    fn parses_else_if_chains_optional_else_and_break() {
        let source = "mod r\nfn grade(s: u32) -> str\n  body:\n    if s >= 90:\n      return \"A\"\n    else if s >= 80:\n      return \"B\"\n    else:\n      return \"C\"\nfn count(n: u32) -> u32\n  body:\n    let mut i: u32 = 0\n    while true:\n      if i == n:\n        break\n      i = i + 1\n    return i\n";
        let module = parse(source).unwrap();
        let [Statement::If { else_body, .. }] = kinds(&module.functions[0].body)[..] else {
            panic!("expected one if");
        };
        assert_eq!(else_body[0].line, 6);
        assert!(matches!(
            &else_body[0].kind,
            Statement::If { else_body, .. } if else_body.len() == 1
        ));
        let Statement::While { body, .. } = &module.functions[1].body[1].kind else {
            panic!("expected while");
        };
        assert!(matches!(
            kinds(body).as_slice(),
            [Statement::If { else_body, .. }, Statement::Assign { .. }] if else_body.is_empty()
        ));
        assert_eq!(body[1].line, 16);
    }

    #[test]
    fn rejects_dangling_and_misindented_else() {
        for bad in [
            "mod r\nfn f() -> i32\n  body:\n    else:\n      return 1\n",
            "mod r\nfn f(x: i32) -> i32\n  body:\n    if x > 0:\n      return 1\n      else:\n        return 2\n    return 0\n",
            "mod r\nfn f(x: i32) -> i32\n  body:\n    if x > 0:\n      return 1\n    else:\n      return 2\n    else:\n      return 3\n",
        ] {
            assert!(parse(bad).is_err(), "should reject: {bad}");
        }
    }
    const VALID: &str = "mod demo\n\npub fn main() -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: result == 0\n  body:\n    return 0\n";
    #[test]
    fn parses_module_and_function() {
        let m = parse(VALID).unwrap();
        assert_eq!(m.name, "demo");
        assert_eq!(m.functions[0].name, "main");
        assert!(matches!(
            kinds(&m.functions[0].body).as_slice(),
            [Statement::Return(Expression::Integer(0))]
        ));
    }
    #[test]
    fn omitted_contract_and_effect_sections_default_to_true_and_none() {
        let source = VALID.replace("  ensures: result == 0\n", "");
        let module = parse(&source).unwrap();
        assert_eq!(module.functions[0].ensures, Expression::Boolean(true));
        let minimal = "mod demo\nfn f() -> i32\n  body:\n    return 1\n";
        let module = parse(minimal).unwrap();
        assert_eq!(module.functions[0].requires, Expression::Boolean(true));
    }

    #[test]
    fn rejects_missing_body_and_out_of_order_sections() {
        let no_body = "mod demo\nfn f() -> i32\n  requires: true\n";
        assert!(parse(no_body).unwrap_err().message.contains("body"));
        let swapped =
            "mod demo\nfn f() -> i32\n  ensures: true\n  requires: true\n  body:\n    return 1\n";
        assert!(parse(swapped).unwrap_err().message.contains("order"));
        let junk = "mod demo\nfn f() -> i32\n  bogus\n  body:\n    return 1\n";
        assert!(parse(junk).unwrap_err().message.contains("section"));
    }

    #[test]
    fn parses_fallible_signatures_results_try_and_match() {
        let source = "mod r\nfn half(x: i32) -> i32 | err(Odd, Negative)\n  body:\n    if x % 2 == 0:\n      return ok(x / 2)\n    else:\n      return err(Odd)\nfn quarter(x: i32) -> i32 | err(Odd, Negative)\n  body:\n    let h: i32 = try half(x)\n    return ok(try half(h))\nfn safe(x: i32) -> i32\n  body:\n    match half(x):\n      ok(v):\n        return v\n      err(e):\n        return 0\n";
        let module = parse(source).unwrap();
        assert_eq!(module.functions[0].errors, vec!["Odd", "Negative"]);
        assert!(matches!(
            kinds(&module.functions[2].body).as_slice(),
            [Statement::Match { ok_binding, err_binding, .. }] if ok_binding == "v" && err_binding == "e"
        ));
        for bad in [
            "mod r\nfn f() -> i32 |err(A)\n  body:\n    return ok(1)\n",
            "mod r\nfn f() -> i32 | err(A,B)\n  body:\n    return ok(1)\n",
            "mod r\nfn f() -> i32 | err(A, A)\n  body:\n    return ok(1)\n",
            "mod r\nfn f() -> i32 | err(ContractViolation)\n  body:\n    return ok(1)\n",
            "mod r\nfn f() -> i32 | oops\n  body:\n    return ok(1)\n",
            "mod r\nfn f() -> i32\n  body:\n    match g():\n      err(e):\n        return 0\n      ok(v):\n        return v\n",
            "mod r\nfn f() -> i32\n  body:\n    match g():\n      ok(v):\n        return v\n",
            "mod r\nfn f() -> i32\n  body:\n    return err(1)\n",
        ] {
            assert!(parse(bad).is_err(), "should reject: {bad}");
        }
    }

    #[test]
    fn rejects_duplicate_function_sections() {
        let source = VALID.replace("  writes: none\n", "  reads: fs\n  writes: none\n");
        assert!(
            parse(&source)
                .unwrap_err()
                .message
                .contains("duplicate `reads:` section")
        );
    }

    #[test]
    fn validates_effect_contract_and_body_section_grammar() {
        for source in [
            VALID.replace("reads: none", "reads: filesystem"),
            VALID.replace("writes: none", "writes: network"),
            VALID.replace("requires: true", "requires: true and"),
            VALID.replace("  body:", "  body: unexpected"),
        ] {
            assert!(
                parse(&source).is_err(),
                "accepted invalid section:\n{source}"
            );
        }
        assert!(parse(VALID).is_ok());
    }

    #[test]
    fn multiplication_binds_tighter_than_addition() {
        let parsed = parse_expression("1 + 2 * 3").unwrap();
        assert!(
            matches!(parsed, Expression::Binary { op: BinaryOp::Add, ref right, .. }
            if matches!(**right, Expression::Binary { op: BinaryOp::Multiply, .. }))
        );
    }

    #[test]
    fn rejects_chained_comparisons_but_accepts_explicit_parenthesization() {
        for expression in ["a < b < c", "a == b != c", "a <= b > c"] {
            let error = parse_expression(expression).unwrap_err();
            assert!(
                error.message.contains("chained comparisons"),
                "{expression}"
            );
            assert!(error.span.is_some());
        }
        assert!(parse_expression("(a < b) == true").is_ok());
    }

    #[test]
    fn enforces_required_spaces_around_logical_operators_and_after_commas() {
        assert!(parse_expression("left or right").is_ok());
        assert!(parse_expression("left  and   right").is_ok());
        for expression in ["left or(right)", "left\tor\tright", "left andright"] {
            assert!(parse_expression(expression).is_err(), "{expression}");
        }
        assert!(parse_expression("call(1, 2)").is_ok());
        assert!(parse_expression("call(1,2)").is_err());
    }

    #[test]
    fn remainder_shares_multiplicative_precedence_and_is_left_associative() {
        let parsed = parse_expression("20 % 6 * 2").unwrap();
        assert!(
            matches!(parsed, Expression::Binary { op: BinaryOp::Multiply, ref left, .. }
            if matches!(**left, Expression::Binary { op: BinaryOp::Remainder, .. }))
        );
        let chained = parse_expression("20 % 6 % 4").unwrap();
        assert!(
            matches!(chained, Expression::Binary { op: BinaryOp::Remainder, ref left, .. }
            if matches!(**left, Expression::Binary { op: BinaryOp::Remainder, .. }))
        );
    }

    #[test]
    fn rejects_incomplete_expression() {
        assert!(parse_expression("1 +").is_err());
        assert!(parse_expression("true false").is_err());
    }

    #[test]
    fn parses_unit_expression_and_grouped_expression_separately() {
        assert_eq!(parse_expression("()").unwrap(), Expression::Unit);
        assert_eq!(
            parse_expression("(1 + 2)").unwrap(),
            parse_expression("1 + 2").unwrap()
        );
    }

    #[test]
    fn embedded_expression_errors_carry_absolute_file_spans() {
        let source = VALID.replace("return 0", "return 0 +");
        let error = parse(&source).unwrap_err();
        assert_eq!(error.line, 9);
        let span = error.span.unwrap();
        let expected = source.find("0 +").unwrap() + 3;
        assert_eq!(span.start, expected);
        assert_eq!(span.end, expected);
        assert_eq!(span.line, 9);
    }

    #[test]
    fn embedded_expression_error_after_unicode_uses_absolute_utf8_offset() {
        let source = VALID.replace("return 0", "return \"مرحبا\" +");
        let error = parse(&source).unwrap_err();
        let span = error.span.unwrap();
        let expected = source.find('+').unwrap() + 1;
        assert_eq!(span.start, expected);
        assert_eq!(span.end, expected);
        assert_eq!(span.line, 9);
    }

    #[test]
    fn parses_local_declaration_assignment_and_return() {
        let source = "mod demo\nfn calc() -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    let mut total: i32 = 1 + 2 * 3\n    total = total + 1\n    return total\n";
        let module = parse(source).unwrap();
        assert_eq!(module.functions[0].body.len(), 3);
        assert!(matches!(
            module.functions[0].body[0].kind,
            Statement::Let { mutable: true, .. }
        ));
        assert!(matches!(
            module.functions[0].body[1].kind,
            Statement::Assign { .. }
        ));
    }

    #[test]
    fn parses_unicode_string_literals_and_escapes() {
        let expression = parse_expression("\"مرحبا\\nIRQ\"").unwrap();
        assert_eq!(expression, Expression::String("مرحبا\nIRQ".into()));
    }

    #[test]
    fn hash_inside_string_is_not_treated_as_comment() {
        let source = VALID
            .replace("-> i32", "-> str")
            .replace("ensures: result == 0", "ensures: true")
            .replace("return 0", "return \"left#right\"");
        let module = parse(&source).unwrap();
        assert!(matches!(
            kinds(&module.functions[0].body).as_slice(),
            [Statement::Return(Expression::String(value))] if value == "left#right"
        ));
    }

    #[test]
    fn rejects_reserved_words_as_module_function_parameter_and_local_names() {
        assert!(
            parse(&VALID.replace("mod demo", "mod return"))
                .unwrap_err()
                .message
                .contains("invalid module declaration")
        );
        assert!(
            parse(&VALID.replace("fn main()", "fn return()"))
                .unwrap_err()
                .message
                .contains("invalid function name")
        );
        let parameter = VALID.replace("main()", "main(return: i32)");
        assert!(
            parse(&parameter)
                .unwrap_err()
                .message
                .contains("invalid parameter name")
        );
        let local = VALID.replace("    return 0", "    let mut: i32 = 0\n    return 0");
        assert!(parse(&local).is_err());
        assert!(
            parse_expression("match")
                .unwrap_err()
                .message
                .contains("reserved word")
        );
    }

    #[test]
    fn rejects_every_reserved_word_as_a_function_identifier() {
        let reserved = [
            "mod", "pub", "fn", "reads", "writes", "requires", "ensures", "body", "none", "let",
            "mut", "if", "else", "while", "return", "or", "and", "not", "true", "false", "i32",
            "u32", "i64", "u64", "bool", "str", "Result", "use", "const", "struct", "enum",
            "errdef", "test", "for", "break", "old", "null", "opt", "some", "match", "try", "ok",
            "err",
        ];
        for word in reserved {
            let source = VALID.replace("fn main()", &format!("fn {word}()"));
            assert!(
                parse(&source).is_err(),
                "reserved function name accepted: {word}"
            );
        }
        assert!(parse(&VALID.replace("fn main()", "fn return_value()")).is_ok());
    }

    #[test]
    fn constants_become_calls_and_must_be_named_literals() {
        let ok = "mod m\nuse geo\n\nconst MAX: i64 = -3\n\nfn f(x: i64) -> i64\n  requires: x < MAX\n  body:\n    return MAX + geo.LIMIT\n";
        let module = parse(ok).unwrap();
        let f = module.functions.iter().find(|f| f.name == "f").unwrap();
        let call = |callee: &str| Expression::Call {
            callee: callee.into(),
            arguments: vec![],
        };
        assert_eq!(
            f.body[0].kind,
            Statement::Return(Expression::Binary {
                left: Box::new(call("__const_MAX")),
                op: BinaryOp::Add,
                right: Box::new(call("geo.__const_LIMIT")),
            })
        );
        assert!(
            matches!(&f.requires, Expression::Binary { right, .. } if **right == call("__const_MAX"))
        );
        for (source, message) in [
            ("const max: i64 = 1", "UPPER_SNAKE_CASE"),
            ("const MAX: i64 = 1 + 1", "a literal"),
            (
                "const MAX: i64 = 1\nconst MAX: i64 = 2",
                "duplicate constant",
            ),
            ("const MAX:i64 = 1", "const NAME: Type = value"),
            (
                "const MAX: i64 = 1\nfn g(MAX: i64) -> i64\n  body:\n    return 1",
                "is a constant",
            ),
        ] {
            let text = format!("mod m\n\n{source}\n\nfn f() -> i64\n  body:\n    return 1\n");
            let errors = parse_all(&text).unwrap_err();
            assert!(
                errors.iter().any(|e| e.message.contains(message)),
                "{source}: {errors:?}"
            );
        }
    }

    #[test]
    fn reserved_words_can_name_fields_but_not_variables() {
        let fields = "mod m\n\nstruct M\n  type: str\n  body: str\n\nenum E\n  A(for: i64)\n\nfn f(m: M) -> str\n  body:\n    let mut n: M = M(type: m.type, body: \"x\")\n    n.body = m.body\n    return n.body\n";
        assert!(parse(fields).is_ok(), "{:?}", parse(fields).err());
        let variable =
            "mod m\n\nfn f() -> str\n  body:\n    let body: str = \"x\"\n    return body\n";
        assert!(parse(variable).is_err());
        let parameter = "mod m\n\nfn f(for: str) -> str\n  body:\n    return for\n";
        assert!(parse(parameter).is_err());
    }

    #[test]
    fn requires_module_function_and_signature_sections_at_canonical_indentation() {
        assert!(
            parse(&VALID.replace("mod demo", "  mod demo"))
                .unwrap_err()
                .message
                .contains("module declaration must not be indented")
        );
        assert!(
            parse(&VALID.replace("pub fn main()", "  pub fn main()"))
                .unwrap_err()
                .message
                .contains("function declaration must not be indented")
        );
        assert!(
            parse(&VALID.replace("  reads:", "    reads:"))
                .unwrap_err()
                .message
                .contains("exactly two leading spaces")
        );
        assert!(
            parse(&VALID.replace("  reads:", "\treads:"))
                .unwrap_err()
                .message
                .contains("tabs are not allowed")
        );
        assert!(parse(&VALID.replace("mod demo", "mod\tdemo")).is_err());
    }

    #[test]
    fn enforces_signature_separator_spaces_from_the_ebnf() {
        for signature in [
            "fn calc(a:i32) -> i32",
            "fn calc(a : i32) -> i32",
            "fn calc(a: i32,b: i32) -> i32",
            "fn calc() ->i32",
            "fn calc()-> i32",
        ] {
            let source = VALID.replace("pub fn main() -> i32", signature);
            assert!(parse(&source).is_err(), "accepted signature `{signature}`");
        }
        let accepted = VALID.replace(
            "pub fn main() -> i32",
            "pub fn calc(a:  i32,  b: i32)  ->  i32",
        );
        assert!(parse(&accepted).is_ok());
    }

    #[test]
    fn rejects_unsupported_body_statement() {
        // A bare call parses as a call statement (the checker then requires `()`).
        let source = VALID.replace("    return 0", "    print(0)");
        assert!(matches!(
            kinds(&parse(&source).unwrap().functions[0].body).as_slice(),
            [Statement::Expr(_)]
        ));
        for statement in ["    x + 1", "    42", "    try", "    (f)(1)"] {
            let source = VALID.replace("    return 0", statement);
            assert!(
                parse(&source)
                    .unwrap_err()
                    .message
                    .contains("unsupported statement"),
                "{statement}"
            );
        }
    }

    #[test]
    fn parses_if_else_return_branches() {
        let source = "mod demo\nfn sign(x: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    if x > 0:\n      return 1\n    else:\n      return 0\n";
        let module = parse(source).unwrap();
        assert!(matches!(
            kinds(&module.functions[0].body).as_slice(),
            [Statement::If { .. }]
        ));
    }

    #[test]
    fn parses_while_with_nested_body() {
        let source = "mod demo\nfn count() -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    let mut n: i32 = 0\n    while n < 3:\n      n = n + 1\n    return n\n";
        let module = parse(source).unwrap();
        assert!(matches!(
            kinds(&module.functions[0].body).as_slice(),
            [Statement::Let { .. }, Statement::While { body, .. }, Statement::Return(_)]
                if matches!(kinds(body).as_slice(), [Statement::Assign { .. }])
        ));
    }

    #[test]
    fn rejects_empty_while_body() {
        let source = "mod demo\nfn count() -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    while true:\n    return 0\n";
        assert!(
            parse(source)
                .unwrap_err()
                .message
                .contains("while body must not be empty")
        );
    }

    #[test]
    fn rejects_excessively_nested_expressions_with_stable_code() {
        let source = format!(
            "{}1{}",
            "(".repeat(MAX_EXPRESSION_DEPTH + 1),
            ")".repeat(MAX_EXPRESSION_DEPTH + 1)
        );
        let error = parse_expression(&source).unwrap_err();
        assert_eq!(error.code, codes::NESTING_LIMIT);
    }

    #[test]
    fn rejects_excessively_nested_blocks_with_stable_code() {
        let mut source = String::from(
            "mod deep\nfn f() -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n",
        );
        for level in 0..=MAX_BLOCK_DEPTH {
            source.push_str(&" ".repeat(4 + 2 * level));
            source.push_str("while true:\n");
        }
        source.push_str(&" ".repeat(4 + 2 * (MAX_BLOCK_DEPTH + 1)));
        source.push_str("return 0\n");
        let error = parse(&source).unwrap_err();
        assert_eq!(error.code, codes::NESTING_LIMIT);
    }

    #[test]
    fn rejects_oversized_module_before_structural_parsing() {
        let source = format!("{}{}", VALID, " ".repeat(irq_lexer::MAX_SOURCE_BYTES));
        let error = parse(&source).unwrap_err();
        assert_eq!(error.code, codes::SOURCE_TOO_LARGE);
    }

    #[test]
    fn structural_errors_receive_utf8_byte_spans_on_crlf_sources() {
        let source = "# تعليق عربي\r\nmod 123\r\n";
        let error = parse(source).unwrap_err();
        assert!(error.message.contains("invalid module declaration"));
        let span = error.span.unwrap();
        assert_eq!(span.start, "# تعليق عربي\r\n".len());
        assert_eq!(span.end, span.start + "mod 123".len());
        assert_eq!(span.line, 2);
        assert_eq!(span.column, 1);

        let source = "mod demo\r\nfn missing_arrow() i32\r\n";
        let error = parse(source).unwrap_err();
        let span = error.span.unwrap();
        assert_eq!(span.start, "mod demo\r\n".len());
        assert_eq!(span.end, source.trim_end_matches("\r\n").len());
        assert_eq!(span.line, 2);
    }

    #[test]
    fn deterministic_fuzz_smoke_never_panics() {
        let alphabet = [
            'a', '1', '_', ' ', '\n', '#', '"', '\\', 'ع', '(', '+', '-', '/', '\t',
        ];
        let mut state = 0xc0ffee_u64;
        for _ in 0..1_000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let length = (state as usize) % 256;
            let mut input = String::with_capacity(length * 2);
            for _ in 0..length {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                input.push(alphabet[(state as usize) % alphabet.len()]);
            }
            assert!(std::panic::catch_unwind(|| parse(&input)).is_ok());
            assert!(std::panic::catch_unwind(|| parse_expression(&input)).is_ok());
        }
    }

    #[test]
    fn deterministic_mutations_of_valid_modules_never_panic() {
        let seed = "mod fuzz\nfn echo(value: i32) -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    let copy: i32 = value\n    if copy > 0:\n      return copy\n    else:\n      return 0\n";
        let alphabet = [
            ' ', '\n', '#', '(', ')', ':', ',', '-', '>', '=', '0', 'x', 'ع',
        ];
        let mut state = 0xabad1dea_u64;
        for iteration in 0..2_000 {
            let mut input = seed.as_bytes().to_vec();
            for _ in 0..1 + (iteration % 3) {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                let index = (state as usize) % input.len();
                let replacement = alphabet[(state.rotate_left(17) as usize) % alphabet.len()];
                input[index] = replacement as u8;
            }
            let input = String::from_utf8(input).expect("mutations preserve UTF-8 boundaries");
            assert!(std::panic::catch_unwind(|| parse(&input)).is_ok());
        }
    }
}

/// Differential tests: the token parser must agree with the original line parser
/// (kept in `legacy.rs` as an oracle) on acceptance and on the AST it builds.
#[cfg(test)]
mod differential {
    use super::*;

    fn corpus() -> Vec<String> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut sources = Vec::new();
        for dir in [
            "bench/reference/irq",
            "examples",
            "crates/irq-cli/tests/fixtures/pass",
        ] {
            let mut entries: Vec<_> = std::fs::read_dir(root.join(dir))
                .unwrap()
                .map(|e| e.unwrap().path())
                .filter(|p| p.extension().is_some_and(|x| x == "irq"))
                .collect();
            entries.sort();
            sources.extend(entries.iter().map(|p| std::fs::read_to_string(p).unwrap()));
        }
        sources
    }

    fn compare(source: &str) -> Option<String> {
        // `use` and qualified names (phase G) and enums (W0) postdate the line parser.
        if source.lines().any(|l| {
            l.starts_with("use ")
                || l.trim_end().ends_with(": fs")
                || l.starts_with("enum ")
                || l.starts_with("const ")
                || l.starts_with("pub const ")
                || l.starts_with("pub enum ")
                || l.starts_with("type ")
                || l.starts_with("pub type ")
                || l.contains("opt<")
                || l.contains("map<")
                || l.contains('{')
                || l.contains("some(")
                || l.contains("none")
                || l.starts_with("test ")
                || l.trim_start().starts_with("auth:")
                || (l.contains("fn ") && l.split('(').next().is_some_and(|h| h.contains('<')))
        }) {
            return None;
        }
        let old = legacy::parse_inner(source);
        let new = structure::parse(source);
        match (old, new) {
            (Ok(a), Ok(b)) if a == b => None,
            // Different spellings of a type the checker rejects either way.
            (Ok(a), Ok(b)) if irq_check::check(&a).is_err() && irq_check::check(&b).is_err() => {
                None
            }
            (Err(_), Err(_)) => None,
            (Ok(a), Ok(b)) => Some(format!("different ASTs\n{a:#?}\n---\n{b:#?}")),
            // The line parser deferred malformed type names to the type checker;
            // the token parser rejects them while parsing. Both reject the program.
            (Ok(a), Err(_)) if irq_check::check(&a).is_err() => None,
            (Ok(_), Err(e)) => Some(format!("new parser rejects: {}", e.message)),
            // Call statements postdate the line parser.
            (Err(_), Ok(b)) if contains_call_statement(&b) => None,
            // Both reject the program, at different stages.
            (Err(_), Ok(b)) if irq_check::check(&b).is_err() => None,
            (Err(e), Ok(_)) => Some(format!("new parser accepts; old said: {}", e.message)),
        }
    }

    fn contains_call_statement(module: &Module) -> bool {
        fn walk(body: &[Stmt]) -> bool {
            body.iter().any(|s| match &s.kind {
                Statement::Expr(_) => true,
                Statement::If {
                    then_body,
                    else_body,
                    ..
                } => walk(then_body) || walk(else_body),
                Statement::While { body, .. } | Statement::For { body, .. } => walk(body),
                Statement::Match {
                    ok_body, err_body, ..
                } => walk(ok_body) || walk(err_body),
                _ => false,
            })
        }
        module.functions.iter().any(|f| walk(&f.body))
    }

    #[test]
    fn agrees_with_the_line_parser_on_every_program() {
        for source in corpus() {
            if let Some(problem) = compare(&source) {
                panic!("{problem}\n--- source ---\n{source}");
            }
        }
    }

    #[test]
    fn agrees_with_the_line_parser_on_mutated_programs() {
        let corpus = corpus();
        let pieces = [
            " ",
            "  ",
            "\n",
            "\t",
            "(",
            ")",
            ":",
            ",",
            "-",
            "x",
            "0",
            "#",
            "=",
            ".",
            "[",
            "]",
            "else:",
            "if ",
            "try ",
            "ok(",
            "| err(A)",
            "for x in ",
            "let ",
            "mut ",
            "return ",
            "break",
            "struct ",
            "pub ",
            "->",
            "\"",
            "ع",
        ];
        let mut state = 0x5eed_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut disagreements = Vec::new();
        for _ in 0..6_000 {
            let source = &corpus[(next() as usize) % corpus.len()];
            let mut chars: Vec<char> = source.chars().collect();
            for _ in 0..1 + next() % 2 {
                let at = (next() as usize) % chars.len().max(1);
                if next() % 2 == 0 {
                    let piece = pieces[(next() as usize) % pieces.len()];
                    for (k, c) in piece.chars().enumerate() {
                        chars.insert(at + k, c);
                    }
                } else if !chars.is_empty() {
                    chars.remove(at.min(chars.len() - 1));
                }
            }
            let mutant: String = chars.into_iter().collect();
            if let Some(problem) = compare(&mutant) {
                disagreements.push(format!("{problem}\n--- source ---\n{mutant}"));
            }
        }
        if let Ok(path) = std::env::var("IRQ_DIFF_DUMP") {
            std::fs::write(path, disagreements.join("\n=====\n")).unwrap();
        }
        assert!(
            disagreements.is_empty(),
            "{} disagreement(s); first:\n{}",
            disagreements.len(),
            disagreements[0]
        );
    }
}

/// The formatter keeps meaning (same AST apart from positions) and is idempotent,
/// on every program and on mutants that still parse.
#[cfg(test)]
mod formatting {
    use super::*;
    use irq_ast::Function;

    fn strip(body: &[Stmt]) -> Vec<Stmt> {
        body.iter()
            .map(|s| Stmt {
                line: 0,
                span: (0, 0),
                expressions: Vec::new(),
                kind: match &s.kind {
                    Statement::If {
                        condition,
                        then_body,
                        else_body,
                    } => Statement::If {
                        condition: condition.clone(),
                        then_body: strip(then_body),
                        else_body: strip(else_body),
                    },
                    Statement::While { condition, body } => Statement::While {
                        condition: condition.clone(),
                        body: strip(body),
                    },
                    Statement::For {
                        binding,
                        iterable,
                        body,
                    } => Statement::For {
                        binding: binding.clone(),
                        iterable: iterable.clone(),
                        body: strip(body),
                    },
                    Statement::Match {
                        scrutinee,
                        ok_binding,
                        ok_body,
                        err_binding,
                        err_body,
                    } => Statement::Match {
                        scrutinee: scrutinee.clone(),
                        ok_binding: ok_binding.clone(),
                        ok_body: strip(ok_body),
                        err_binding: err_binding.clone(),
                        err_body: strip(err_body),
                    },
                    Statement::MatchEnum { scrutinee, arms } => Statement::MatchEnum {
                        scrutinee: scrutinee.clone(),
                        arms: arms
                            .iter()
                            .map(|arm| irq_ast::EnumArm {
                                line: 0,
                                body: strip(&arm.body),
                                ..arm.clone()
                            })
                            .collect(),
                    },
                    other => other.clone(),
                },
            })
            .collect()
    }

    fn meaning(module: &Module) -> Module {
        let mut m = module.clone();
        for s in &mut m.structs {
            s.line = 0;
        }
        for u in &mut m.uses {
            u.line = 0;
        }
        for e in &mut m.enums {
            e.line = 0;
            for v in &mut e.variants {
                v.line = 0;
            }
        }
        m.functions = m
            .functions
            .iter()
            .map(|f| Function {
                signature: String::new(),
                line: 0,
                body: strip(&f.body),
                ..f.clone()
            })
            .collect();
        for t in &mut m.tests {
            t.line = 0;
            t.body = strip(&t.body);
        }
        m
    }

    fn check_formatting(source: &str) {
        let Ok(original) = parse(source) else { return };
        let formatted = format_source(source).expect("valid source formats");
        let reparsed = parse(&formatted)
            .unwrap_or_else(|e| panic!("formatted output does not parse: {e:?}\n{formatted}"));
        // Meaning is defined for programs that type-check; those must not change.
        if irq_check::check(&original).is_ok() {
            assert_eq!(
                meaning(&original),
                meaning(&reparsed),
                "meaning changed:\n{source}\n---\n{formatted}"
            );
        }
        assert_eq!(
            format_source(&formatted).unwrap(),
            formatted,
            "not idempotent:\n{formatted}"
        );
    }

    fn corpus() -> Vec<String> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut sources = Vec::new();
        for dir in ["bench/reference/irq", "examples", "examples/project/src"] {
            for entry in std::fs::read_dir(root.join(dir)).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().is_some_and(|x| x == "irq") {
                    sources.push(std::fs::read_to_string(path).unwrap());
                }
            }
        }
        sources.sort();
        sources
    }

    #[test]
    fn formats_every_program_without_changing_meaning() {
        for source in corpus() {
            check_formatting(&source);
        }
    }

    #[test]
    fn formats_spacing_variants_canonically() {
        let messy = "mod  m\n# note\nfn f(a: i32, b: list<i64>) -> i64 | err(E)\n  requires: a>0 and len(b)  >  0\n  body:\n    let   mut  x: list<i64>= [1, 2,  -3]\n    let y: i64 = - g( a ) * (2+-3)\n\n\n    x = push( x , -1 )\n    if not(a == 1)  or  -g(a)<0:\n      return ok(y)\n    return err( E )\nfn g(a: i32) -> i64\n  body:\n    return to_i64(a)\n";
        let expected = "mod m\n\n# note\nfn f(a: i32, b: list<i64>) -> i64 | err(E)\n  requires: a > 0 and len(b) > 0\n  body:\n    let mut x: list<i64> = [1, 2, -3]\n    let y: i64 = -g(a) * (2 + -3)\n\n    x = push(x, -1)\n    if not (a == 1) or -g(a) < 0:\n      return ok(y)\n    return err(E)\n\nfn g(a: i32) -> i64\n  body:\n    return to_i64(a)\n";
        assert_eq!(format_source(messy).unwrap(), expected);
        check_formatting(messy);
    }

    #[test]
    fn formatting_preserves_meaning_on_mutants() {
        let corpus = corpus();
        let pieces = [
            " ", "  ", "-", "(", ")", "x", "0", "#", ". ", "not ", "- ", " - ",
        ];
        let mut state = 0xf0f0_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..4_000 {
            let source = &corpus[(next() as usize) % corpus.len()];
            let mut chars: Vec<char> = source.chars().collect();
            let at = (next() as usize) % chars.len();
            let piece = pieces[(next() as usize) % pieces.len()];
            for (k, c) in piece.chars().enumerate() {
                chars.insert(at + k, c);
            }
            check_formatting(&chars.into_iter().collect::<String>());
        }
    }
}
