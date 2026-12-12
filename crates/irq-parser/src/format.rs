//! Canonical formatter. Line structure, indentation and comments are kept; inside
//! each line the tokens are re-joined with canonical spacing. Only valid modules
//! are formatted, and formatting never changes the parsed meaning (tested).

use crate::{ParseError, parse};
use irq_lexer::{Token, TokenKind};

/// Formats a module. Fails (with the parse error) if the source is not valid IRQ.
pub fn format_source(source: &str) -> Result<String, ParseError> {
    parse(source)?;
    format_checked(source)
}

/// Formats a file of a web feature (no `mod` line). Fails like [`format_source`].
pub fn format_unit(source: &str) -> Result<String, ParseError> {
    crate::parse_unit(source, "unit").map_err(|mut e| e.remove(0))?;
    format_checked(source)
}

/// Formats source that already parsed.
fn format_checked(source: &str) -> Result<String, ParseError> {
    let source = source.replace("\r\n", "\n");
    let tokens = irq_lexer::lex(&source).map_err(|e| ParseError {
        code: e.code,
        line: e.span.line,
        message: e.message,
        span: Some(e.span),
    })?;
    let mut by_line: Vec<Vec<Token>> = vec![Vec::new(); source.lines().count() + 2];
    for token in tokens {
        if !matches!(token.kind, TokenKind::Newline | TokenKind::Eof) {
            by_line[token.span.line].push(token);
        }
    }
    let mut out: Vec<String> = Vec::new();
    let mut previous_blank = true;
    for (index, raw) in source.lines().enumerate() {
        let tokens = &by_line[index + 1];
        if tokens.is_empty() {
            let comment = raw.trim();
            if comment.is_empty() {
                // At most one blank line in a row, none at the start.
                if !previous_blank {
                    out.push(String::new());
                }
                previous_blank = true;
            } else {
                let indent = raw.len() - raw.trim_start().len();
                out.push(format!("{}{comment}", &raw[..indent]));
                previous_blank = false;
            }
            continue;
        }
        let indent = " ".repeat(raw.len() - raw.trim_start().len());
        let text = format_line(&source, tokens);
        // A blank line before each top-level item; constants may stand together.
        let top_level = indent.is_empty()
            && ["fn ", "pub ", "struct ", "enum ", "test "]
                .iter()
                .any(|k| text.starts_with(k));
        let is_const = |line: &str| line.starts_with("const ") || line.starts_with("pub const ");
        let after_const = out.last().is_some_and(|l| is_const(l));
        let grouped = is_const(&text) && after_const;
        if top_level && !previous_blank && !out.is_empty() && !grouped {
            // Comments right above an item belong to it: the blank line goes
            // before them.
            let mut at = out.len();
            while at > 0 && out[at - 1].starts_with('#') {
                at -= 1;
            }
            if at > 0 && !out[at - 1].is_empty() {
                out.insert(at, String::new());
            }
        }
        out.push(format!("{indent}{text}"));
        previous_blank = false;
    }
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    Ok(if out.is_empty() {
        String::new()
    } else {
        format!("{}\n", out.join("\n"))
    })
}

/// Words that are followed by a space even before `(`.
const SPACED_KEYWORDS: &[&str] = &[
    "if", "while", "for", "in", "match", "return", "not", "try", "and", "or", "let", "mut", "else",
    "mod", "use", "fn", "pub", "struct", "enum", "test",
];

fn ident(token: &Token) -> Option<&str> {
    match &token.kind {
        TokenKind::Ident(name) => Some(name),
        _ => None,
    }
}

fn is_binary(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::Plus
            | TokenKind::Minus
            | TokenKind::Star
            | TokenKind::Slash
            | TokenKind::Percent
            | TokenKind::EqEq
            | TokenKind::NotEq
            | TokenKind::Lt
            | TokenKind::Le
            | TokenKind::Gt
            | TokenKind::Ge
            | TokenKind::Eq
            | TokenKind::Arrow
            | TokenKind::FatArrow
            | TokenKind::Pipe
    )
}

fn format_line(source: &str, tokens: &[Token]) -> String {
    // `list<i64>= []` lexes `>=` as one token; give the `let` its `>` and `=` back.
    let mut tokens = tokens.to_vec();
    if ident(&tokens[0]) == Some("let")
        && !tokens.iter().any(|t| matches!(t.kind, TokenKind::Eq))
        && let Some(ge) = tokens.iter().position(|t| matches!(t.kind, TokenKind::Ge))
    {
        let span = tokens[ge].span;
        tokens[ge] = Token {
            kind: TokenKind::Gt,
            span: irq_lexer::Span {
                end: span.start + 1,
                ..span
            },
        };
        tokens.insert(
            ge + 1,
            Token {
                kind: TokenKind::Eq,
                span: irq_lexer::Span {
                    start: span.start + 1,
                    ..span
                },
            },
        );
    }
    let in_type = type_tokens(&tokens);
    let mut out = String::new();
    for (i, token) in tokens.iter().enumerate() {
        if i > 0 && space_between(&tokens, i, &in_type) {
            out.push(' ');
        }
        out.push_str(&source[token.span.start..token.span.end]);
    }
    out
}

/// Marks the tokens of `list<...>`, `opt<...>` and `map<..., ...>` types, which are
/// written without spaces (except one after a comma inside `map<K, V>`).
fn type_tokens(tokens: &[Token]) -> Vec<bool> {
    let mut marks = vec![false; tokens.len()];
    // `fn name<T, U: Ordered>(`: the name, its type parameters and the `(` are written
    // together.
    let head = usize::from(ident(&tokens[0]) == Some("pub"));
    if ident(&tokens[head]) == Some("fn")
        && matches!(
            tokens.get(head + 1).map(|t| &t.kind),
            Some(TokenKind::Ident(_))
        )
        && matches!(tokens.get(head + 2).map(|t| &t.kind), Some(TokenKind::Lt))
        && let Some(close) = tokens
            .iter()
            .skip(head + 2)
            .position(|t| {
                !matches!(
                    t.kind,
                    TokenKind::Lt | TokenKind::Ident(_) | TokenKind::Comma | TokenKind::Colon
                )
            })
            .map(|p| p + head + 2)
        && matches!(tokens[close].kind, TokenKind::Gt)
        && matches!(
            tokens.get(close + 1).map(|t| &t.kind),
            Some(TokenKind::LParen)
        )
    {
        marks[head + 1..=close + 1]
            .iter_mut()
            .for_each(|m| *m = true);
    }
    let mut i = 0;
    while i < tokens.len() {
        // `Page<T>`: a generic struct (a CamelCase name; `MAX < LIMIT` is a comparison).
        let generic_struct = ident(&tokens[i]).is_some_and(|name| {
            name.starts_with(|c: char| c.is_ascii_uppercase())
                && name.chars().any(|c| c.is_ascii_lowercase())
        });
        let starts_type = (matches!(ident(&tokens[i]), Some("list" | "opt" | "map"))
            || generic_struct)
            && matches!(tokens.get(i + 1).map(|t| &t.kind), Some(TokenKind::Lt))
            && matches!(
                tokens.get(i + 2).map(|t| &t.kind),
                Some(TokenKind::Ident(_))
            );
        if !starts_type {
            i += 1;
            continue;
        }
        // Only a well-formed `list<...>` (names and angle brackets, closed) counts.
        let mut depth = 0;
        let mut end = None;
        for (j, token) in tokens.iter().enumerate().skip(i) {
            match token.kind {
                TokenKind::Lt => depth += 1,
                TokenKind::Gt => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(j);
                        break;
                    }
                }
                TokenKind::Ident(_) | TokenKind::Comma | TokenKind::Dot => {}
                _ => break,
            }
        }
        match end {
            Some(end) => {
                marks[i..=end].iter_mut().for_each(|m| *m = true);
                i = end + 1;
            }
            None => i += 1,
        }
    }
    marks
}

/// A minus is unary when nothing that ends an operand comes before it.
fn is_unary_minus(tokens: &[Token], i: usize) -> bool {
    if !matches!(tokens[i].kind, TokenKind::Minus) {
        return false;
    }
    match tokens.get(i.wrapping_sub(1)) {
        None => true,
        Some(prev) => match &prev.kind {
            TokenKind::Ident(word) => SPACED_KEYWORDS.contains(&word.as_str()),
            TokenKind::Number(_)
            | TokenKind::String(_)
            | TokenKind::RParen
            | TokenKind::RBracket
            | TokenKind::RBrace => false,
            _ => true,
        },
    }
}

fn space_between(tokens: &[Token], i: usize, in_type: &[bool]) -> bool {
    let (prev, next) = (&tokens[i - 1], &tokens[i]);
    if in_type[i - 1] && in_type[i] {
        // One space after `,` and after the `:` of `<T: Ordered>`.
        return matches!(prev.kind, TokenKind::Comma | TokenKind::Colon);
    }
    if is_unary_minus(tokens, i - 1) {
        return false;
    }
    match (&prev.kind, &next.kind) {
        (
            _,
            TokenKind::Comma
            | TokenKind::Colon
            | TokenKind::RParen
            | TokenKind::RBracket
            | TokenKind::RBrace
            | TokenKind::Dot,
        ) => false,
        (TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace | TokenKind::Dot, _) => false,
        (TokenKind::Comma | TokenKind::Colon, _) => true,
        // `f(` and `ok(`, but `if (`, `not (`, `return (`.
        (TokenKind::Ident(word), TokenKind::LParen) => SPACED_KEYWORDS.contains(&word.as_str()),
        (_, TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace) => true,
        (a, b) if is_binary(a) || is_binary(b) => true,
        _ => true,
    }
}
