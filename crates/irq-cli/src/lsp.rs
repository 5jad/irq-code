//! `irq lsp`: a Language Server Protocol server on stdin/stdout.
//!
//! Supports diagnostics (parse and type errors, published on open/change),
//! whole-document formatting, go-to-definition and hover for functions,
//! structs, enums and variants. Single-file analysis: `use` of other modules is reported as unknown
//! unless the project is checked with `irq check-project`. No dependencies: the
//! small JSON reader/writer below covers what the protocol needs.

use std::collections::HashMap;
use std::io::{BufRead, Write};

// ------------------------------------------------------------------ JSON

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn path(&self, keys: &[&str]) -> Option<&Json> {
        keys.iter().try_fold(self, |v, k| v.get(k))
    }
    fn str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    fn num(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }

    fn write(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Num(n) if n.fract() == 0.0 && n.abs() < 1e15 => {
                out.push_str(&(*n as i64).to_string())
            }
            Json::Num(n) => out.push_str(&n.to_string()),
            Json::Str(s) => {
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
            Json::Arr(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write(out);
                }
                out.push(']');
            }
            Json::Obj(fields) => {
                out.push('{');
                for (i, (k, v)) in fields.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    Json::Str(k.clone()).write(out);
                    out.push(':');
                    v.write(out);
                }
                out.push('}');
            }
        }
    }
}

pub fn parse_json(text: &str) -> Option<Json> {
    let mut p = JsonParser {
        chars: text.chars().collect(),
        pos: 0,
    };
    let value = p.value()?;
    p.ws();
    (p.pos == p.chars.len()).then_some(value)
}

struct JsonParser {
    chars: Vec<char>,
    pos: usize,
}

impl JsonParser {
    fn ws(&mut self) {
        while self.chars.get(self.pos).is_some_and(|c| c.is_whitespace()) {
            self.pos += 1;
        }
    }
    fn eat(&mut self, c: char) -> Option<()> {
        self.ws();
        (self.chars.get(self.pos) == Some(&c)).then(|| self.pos += 1)
    }
    fn value(&mut self) -> Option<Json> {
        self.ws();
        match *self.chars.get(self.pos)? {
            '{' => {
                self.pos += 1;
                let mut fields = Vec::new();
                if self.eat('}').is_some() {
                    return Some(Json::Obj(fields));
                }
                loop {
                    self.ws();
                    let Json::Str(key) = self.string()? else {
                        return None;
                    };
                    self.eat(':')?;
                    fields.push((key, self.value()?));
                    if self.eat(',').is_none() {
                        self.eat('}')?;
                        return Some(Json::Obj(fields));
                    }
                }
            }
            '[' => {
                self.pos += 1;
                let mut items = Vec::new();
                if self.eat(']').is_some() {
                    return Some(Json::Arr(items));
                }
                loop {
                    items.push(self.value()?);
                    if self.eat(',').is_none() {
                        self.eat(']')?;
                        return Some(Json::Arr(items));
                    }
                }
            }
            '"' => self.string(),
            't' => self.word("true", Json::Bool(true)),
            'f' => self.word("false", Json::Bool(false)),
            'n' => self.word("null", Json::Null),
            _ => {
                let start = self.pos;
                while self
                    .chars
                    .get(self.pos)
                    .is_some_and(|c| c.is_ascii_digit() || "+-.eE".contains(*c))
                {
                    self.pos += 1;
                }
                self.chars[start..self.pos]
                    .iter()
                    .collect::<String>()
                    .parse()
                    .ok()
                    .map(Json::Num)
            }
        }
    }
    fn word(&mut self, word: &str, value: Json) -> Option<Json> {
        let end = self.pos + word.len();
        (self.chars.get(self.pos..end)?.iter().collect::<String>() == word).then(|| {
            self.pos = end;
            value
        })
    }
    fn string(&mut self) -> Option<Json> {
        if self.chars.get(self.pos) != Some(&'"') {
            return None;
        }
        self.pos += 1;
        let mut out = String::new();
        loop {
            let c = *self.chars.get(self.pos)?;
            self.pos += 1;
            match c {
                '"' => return Some(Json::Str(out)),
                '\\' => {
                    let e = *self.chars.get(self.pos)?;
                    self.pos += 1;
                    match e {
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'b' => out.push('\u{8}'),
                        'f' => out.push('\u{c}'),
                        'u' => {
                            let hex: String =
                                self.chars.get(self.pos..self.pos + 4)?.iter().collect();
                            self.pos += 4;
                            let mut code = u32::from_str_radix(&hex, 16).ok()?;
                            // Surrogate pair.
                            if (0xD800..0xDC00).contains(&code)
                                && self.chars.get(self.pos) == Some(&'\\')
                            {
                                let low: String =
                                    self.chars.get(self.pos + 2..self.pos + 6)?.iter().collect();
                                let low = u32::from_str_radix(&low, 16).ok()?;
                                self.pos += 6;
                                code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                            }
                            out.push(char::from_u32(code)?);
                        }
                        other => out.push(other),
                    }
                }
                c => out.push(c),
            }
        }
    }
}

fn obj(fields: Vec<(&str, Json)>) -> Json {
    Json::Obj(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

// ------------------------------------------------------------- positions

/// LSP position (0-based line, UTF-16 column) of a byte offset.
fn position(text: &str, offset: usize) -> Json {
    let offset = offset.min(text.len());
    let before = &text[..offset];
    let line = before.matches('\n').count();
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let character: usize = text[line_start..offset].chars().map(char::len_utf16).sum();
    obj(vec![
        ("line", Json::Num(line as f64)),
        ("character", Json::Num(character as f64)),
    ])
}

/// Byte offset of an LSP position.
fn offset(text: &str, line: usize, character: usize) -> usize {
    let mut line_start = 0;
    for _ in 0..line {
        match text[line_start..].find('\n') {
            Some(i) => line_start += i + 1,
            None => return text.len(),
        }
    }
    let mut units = 0;
    for (i, c) in text[line_start..].char_indices() {
        if units >= character || c == '\n' {
            return line_start + i;
        }
        units += c.len_utf16();
    }
    text.len()
}

fn range(text: &str, start: usize, end: usize) -> Json {
    obj(vec![
        ("start", position(text, start)),
        ("end", position(text, end)),
    ])
}

fn line_range(text: &str, line: usize) -> (usize, usize) {
    let start = offset(text, line.saturating_sub(1), 0);
    let end = text[start..].find('\n').map_or(text.len(), |i| start + i);
    (start, end)
}

// ------------------------------------------------------------- analysis

fn diagnostics(text: &str) -> Json {
    let mut out = Vec::new();
    let mut push = |start: usize, end: usize, code: &str, message: String| {
        out.push(obj(vec![
            ("range", range(text, start, end)),
            ("severity", Json::Num(1.0)),
            ("code", Json::Str(code.to_owned())),
            ("source", Json::Str("irq".into())),
            ("message", Json::Str(message)),
        ]));
    };
    match irq_parser::parse_all(text) {
        Err(errors) => {
            for e in errors {
                let (start, end) = e
                    .span
                    .map_or_else(|| line_range(text, e.line), |s| (s.start, s.end));
                push(start, end, e.code, e.message);
            }
        }
        Ok(module) => {
            if let Err(errors) = irq_check::check(&module) {
                for e in errors {
                    let fallback = module
                        .functions
                        .iter()
                        .find(|f| f.name == e.function)
                        .map_or(1, |f| f.line);
                    let (start, end) = e
                        .span
                        .unwrap_or_else(|| line_range(text, e.line.unwrap_or(fallback)));
                    push(start, end, e.code, e.message);
                }
            }
        }
    }
    Json::Arr(out)
}

/// The identifier under the cursor, if any.
fn word_at(text: &str, at: usize) -> Option<String> {
    let tokens = irq_lexer::lex(text).ok()?;
    tokens.into_iter().find_map(|t| match t.kind {
        irq_lexer::TokenKind::Ident(name) if t.span.start <= at && at <= t.span.end => Some(name),
        _ => None,
    })
}

/// `(line, header text)` of the function, struct, enum or enum variant named `name`.
fn definition(text: &str, name: &str) -> Option<(usize, String)> {
    let module = irq_parser::parse(text).ok()?;
    if let Some(f) = module.functions.iter().find(|f| f.name == name) {
        return Some((f.line, f.signature.clone()));
    }
    module
        .structs
        .iter()
        .find(|s| s.name == name)
        .map(|s| {
            let fields: Vec<String> = s
                .fields
                .iter()
                .map(|f| format!("  {}: {}", f.name, f.ty))
                .collect();
            (s.line, format!("struct {}\n{}", s.name, fields.join("\n")))
        })
        .or_else(|| {
            // An enum by its name, or by one of its variants (shown with the whole enum).
            let e = module
                .enums
                .iter()
                .find(|e| e.name == name || e.variants.iter().any(|v| v.name == name))?;
            let variants: Vec<String> = e
                .variants
                .iter()
                .map(|v| match &v.fields {
                    None => format!("  {}", v.name),
                    Some(fields) => {
                        let fields: Vec<String> = fields
                            .iter()
                            .map(|f| format!("{}: {}", f.name, f.ty))
                            .collect();
                        format!("  {}({})", v.name, fields.join(", "))
                    }
                })
                .collect();
            let line = e
                .variants
                .iter()
                .find(|v| v.name == name)
                .map_or(e.line, |v| v.line);
            Some((line, format!("enum {}\n{}", e.name, variants.join("\n"))))
        })
}

// ------------------------------------------------------------- transport

fn read_message(input: &mut impl BufRead) -> Option<Json> {
    let mut length = None;
    loop {
        let mut header = String::new();
        if input.read_line(&mut header).ok()? == 0 {
            return None;
        }
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some(value) = header.strip_prefix("Content-Length:") {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let mut body = vec![0; length?];
    input.read_exact(&mut body).ok()?;
    parse_json(&String::from_utf8(body).ok()?)
}

fn send(output: &mut impl Write, message: Json) {
    let mut body = String::new();
    message.write(&mut body);
    let _ = write!(output, "Content-Length: {}\r\n\r\n{body}", body.len());
    let _ = output.flush();
}

fn response(id: &Json, result: Json) -> Json {
    obj(vec![
        ("jsonrpc", Json::Str("2.0".into())),
        ("id", id.clone()),
        ("result", result),
    ])
}

/// Runs the server until `exit`. Returns the process exit code.
pub fn serve(input: &mut impl BufRead, output: &mut impl Write) -> i32 {
    let mut documents: HashMap<String, String> = HashMap::new();
    let mut shutdown = false;
    while let Some(message) = read_message(input) {
        let method = message
            .get("method")
            .and_then(Json::str)
            .unwrap_or_default()
            .to_owned();
        let id = message.get("id").cloned();
        let params = message.get("params").cloned().unwrap_or(Json::Null);
        let uri = params
            .path(&["textDocument", "uri"])
            .and_then(Json::str)
            .unwrap_or_default()
            .to_owned();
        let publish = |output: &mut dyn Write, uri: &str, diagnostics: Json| {
            let mut out = output;
            send(
                &mut out,
                obj(vec![
                    ("jsonrpc", Json::Str("2.0".into())),
                    (
                        "method",
                        Json::Str("textDocument/publishDiagnostics".into()),
                    ),
                    (
                        "params",
                        obj(vec![
                            ("uri", Json::Str(uri.to_owned())),
                            ("diagnostics", diagnostics),
                        ]),
                    ),
                ]),
            );
        };
        match method.as_str() {
            "initialize" => send(
                output,
                response(
                    &id.unwrap_or(Json::Null),
                    obj(vec![
                        (
                            "capabilities",
                            obj(vec![
                                ("textDocumentSync", Json::Num(1.0)),
                                ("documentFormattingProvider", Json::Bool(true)),
                                ("definitionProvider", Json::Bool(true)),
                                ("hoverProvider", Json::Bool(true)),
                            ]),
                        ),
                        (
                            "serverInfo",
                            obj(vec![
                                ("name", Json::Str("irq".into())),
                                ("version", Json::Str(env!("CARGO_PKG_VERSION").into())),
                            ]),
                        ),
                    ]),
                ),
            ),
            "textDocument/didOpen" | "textDocument/didChange" => {
                let text = if method.ends_with("didOpen") {
                    params.path(&["textDocument", "text"]).and_then(Json::str)
                } else {
                    match params.get("contentChanges") {
                        Some(Json::Arr(changes)) => changes
                            .last()
                            .and_then(|c| c.get("text"))
                            .and_then(Json::str),
                        _ => None,
                    }
                };
                if let Some(text) = text {
                    documents.insert(uri.clone(), text.to_owned());
                    publish(output, &uri, diagnostics(text));
                }
            }
            "textDocument/didClose" => {
                documents.remove(&uri);
                publish(output, &uri, Json::Arr(Vec::new()));
            }
            "textDocument/formatting" => {
                let edits = documents
                    .get(&uri)
                    .and_then(|text| {
                        let formatted = irq_parser::format_source(text).ok()?;
                        (formatted != *text).then(|| {
                            Json::Arr(vec![obj(vec![
                                ("range", range(text, 0, text.len())),
                                ("newText", Json::Str(formatted)),
                            ])])
                        })
                    })
                    .unwrap_or(Json::Arr(Vec::new()));
                send(output, response(&id.unwrap_or(Json::Null), edits));
            }
            "textDocument/definition" | "textDocument/hover" => {
                let found = documents.get(&uri).and_then(|text| {
                    let line = params.path(&["position", "line"]).and_then(Json::num)? as usize;
                    let character = params
                        .path(&["position", "character"])
                        .and_then(Json::num)? as usize;
                    let word = word_at(text, offset(text, line, character))?;
                    let (def_line, header) = definition(text, &word)?;
                    let (start, end) = line_range(text, def_line);
                    Some(if method.ends_with("definition") {
                        obj(vec![
                            ("uri", Json::Str(uri.clone())),
                            ("range", range(text, start, end)),
                        ])
                    } else {
                        obj(vec![(
                            "contents",
                            obj(vec![
                                ("kind", Json::Str("markdown".into())),
                                ("value", Json::Str(format!("```irq\n{header}\n```"))),
                            ]),
                        )])
                    })
                });
                send(
                    output,
                    response(&id.unwrap_or(Json::Null), found.unwrap_or(Json::Null)),
                );
            }
            "shutdown" => {
                shutdown = true;
                send(output, response(&id.unwrap_or(Json::Null), Json::Null));
            }
            "exit" => return if shutdown { 0 } else { 1 },
            _ => {
                // Unknown requests get "method not found"; notifications are ignored.
                if let Some(id) = id {
                    send(
                        output,
                        obj(vec![
                            ("jsonrpc", Json::Str("2.0".into())),
                            ("id", id),
                            (
                                "error",
                                obj(vec![
                                    ("code", Json::Num(-32601.0)),
                                    (
                                        "message",
                                        Json::Str(format!("unsupported method `{method}`")),
                                    ),
                                ]),
                            ),
                        ]),
                    );
                }
            }
        }
    }
    if shutdown { 0 } else { 1 }
}
