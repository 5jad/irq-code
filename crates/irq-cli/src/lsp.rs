//! `irq lsp`: a Language Server Protocol server on stdin/stdout.
//!
//! Supports diagnostics (parse and type errors, published on open/change),
//! whole-document formatting, go-to-definition and hover for functions,
//! structs, enums and variants. Single-file analysis: `use` of other modules is reported as unknown
//! unless the project is checked with `irq check-project`. No dependencies: the
//! small JSON reader/writer below covers what the protocol needs.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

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
    pub(crate) fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn path(&self, keys: &[&str]) -> Option<&Json> {
        keys.iter().try_fold(self, |v, k| v.get(k))
    }
    pub(crate) fn str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    pub(crate) fn num(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }

    pub(crate) fn write(&self, out: &mut String) {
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

pub(crate) fn obj(fields: Vec<(&str, Json)>) -> Json {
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

fn diagnostics(text: &str, imports: &[irq_ast::Interface]) -> Json {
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
            if let Err(errors) = irq_check::check_with(&module, imports) {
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
    definition_in(&module, name)
}

/// Like [`definition`], in a parsed module.
fn definition_in(module: &irq_ast::Module, name: &str) -> Option<(usize, String)> {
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

// ------------------------------------------------------------- projects
//
// A file listed in `sources` of an `irq.toml` (not an irq-web app) is checked
// with the interfaces of the project's other modules, so `use geo` and
// `geo.area(...)` resolve, and definition and hover reach the other files.

/// The other modules of the project that lists `uri`, parsed from the editor's
/// buffers when open and from disk otherwise: `(path, text, module)`.
fn project_modules(
    uri: &str,
    documents: &HashMap<String, String>,
) -> Option<Vec<(PathBuf, String, irq_ast::Module)>> {
    let path = uri_path(uri)?;
    let mut dir = path.parent()?;
    let root = loop {
        if dir.join("irq.toml").is_file() {
            break dir;
        }
        dir = dir.parent()?;
    };
    let manifest =
        irq_project::parse_manifest(&std::fs::read_to_string(root.join("irq.toml")).ok()?).ok()?;
    let same = |a: &Path, b: &Path| match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    };
    if !manifest.sources.iter().any(|s| same(&root.join(s), &path)) {
        return None;
    }
    let mut out = Vec::new();
    for source in &manifest.sources {
        let file = root.join(source);
        if same(&file, &path) {
            continue;
        }
        let text = documents
            .get(&file_uri(&file))
            .cloned()
            .or_else(|| std::fs::read_to_string(&file).ok())?;
        // A module that does not parse yet contributes nothing.
        if let Ok(module) = irq_parser::parse(&text) {
            out.push((file, text, module));
        }
    }
    // Fetched dependencies (`irq fetch`); none when they are missing or stale.
    if let Ok(canonical) = std::fs::canonicalize(root) {
        for loaded in irq_project::load_dependencies(&canonical, &manifest).unwrap_or_default() {
            let file = canonical.join(&loaded.relative_path);
            if let Ok(text) = std::fs::read_to_string(&file) {
                out.push((file, text, loaded.module));
            }
        }
    }
    Some(out)
}

/// The interfaces a project file sees (none outside a project).
fn imports_of(uri: &str, documents: &HashMap<String, String>) -> Vec<irq_ast::Interface> {
    project_modules(uri, documents)
        .unwrap_or_default()
        .iter()
        .map(|(_, _, m)| irq_ast::interface(m))
        .collect()
}

// ------------------------------------------------------------- web apps
//
// A file under `app/` of a folder with `irq.toml` belongs to an irq-web app. It
// has no `mod` line, and its meaning depends on the other files of its
// feature and on the features it uses, so it is checked as part of the whole
// app (with the editor's unsaved buffers), not alone.

/// A `file://` URI as a path (percent escapes decoded).
fn uri_path(uri: &str) -> Option<PathBuf> {
    let raw = uri.strip_prefix("file://")?;
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let text = String::from_utf8(out).ok()?;
    // `file:///C:/x` on Windows.
    let text = match text.strip_prefix('/') {
        Some(rest) if rest.get(1..2) == Some(":") => rest.to_owned(),
        _ => text,
    };
    Some(PathBuf::from(text))
}

/// `(app root, path relative to it)` when `uri` is a file of an irq-web app.
fn app_of(uri: &str) -> Option<(PathBuf, PathBuf)> {
    let path = uri_path(uri)?;
    let mut dir = path.parent()?;
    loop {
        if dir.join("irq.toml").is_file() && dir.join("app").is_dir() {
            let relative = path.strip_prefix(dir).ok()?.to_owned();
            return relative
                .starts_with("app")
                .then(|| (dir.to_owned(), relative));
        }
        dir = dir.parent()?;
    }
}

fn file_uri(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if text.starts_with('/') {
        format!("file://{text}")
    } else {
        format!("file:///{text}")
    }
}

/// The open buffers of the app at `root`, relative to it.
fn buffers(documents: &HashMap<String, String>, root: &Path) -> Vec<(PathBuf, String)> {
    documents
        .iter()
        .filter_map(|(uri, text)| {
            let (r, relative) = app_of(uri)?;
            (r == root).then(|| (relative, text.clone()))
        })
        .collect()
}

/// The diagnostics of one app file, from checking the whole app.
fn app_diagnostics(text: &str, relative: &Path, problems: &[irq_web::WebDiagnostic]) -> Json {
    let mut out = Vec::new();
    for p in problems {
        if p.file.as_deref() != Some(relative) {
            continue;
        }
        let (start, end) = p
            .span
            .unwrap_or_else(|| line_range(text, p.line.unwrap_or(1).max(1)));
        out.push(obj(vec![
            ("range", range(text, start, end)),
            ("severity", Json::Num(1.0)),
            ("code", Json::Str(p.code.to_owned())),
            ("source", Json::Str("irq web".into())),
            ("message", Json::Str(p.message.clone())),
        ]));
    }
    Json::Arr(out)
}

/// The identifier under the cursor and the module it is qualified with
/// (`products` in `products.find_product`).
fn qualified_at(text: &str, at: usize) -> Option<(Option<String>, String)> {
    let tokens = irq_lexer::lex(text).ok()?;
    let index = tokens.iter().position(|t| {
        matches!(t.kind, irq_lexer::TokenKind::Ident(_)) && t.span.start <= at && at <= t.span.end
    })?;
    let irq_lexer::TokenKind::Ident(name) = &tokens[index].kind else {
        return None;
    };
    let qualifier = match (index.checked_sub(2), index.checked_sub(1)) {
        (Some(q), Some(dot)) if matches!(tokens[dot].kind, irq_lexer::TokenKind::Dot) => {
            match &tokens[q].kind {
                irq_lexer::TokenKind::Ident(m) => Some(m.clone()),
                _ => None,
            }
        }
        _ => None,
    };
    Some((qualifier, name.clone()))
}

/// What the cursor names in an app file: `(file, line, markdown)`.
fn app_lookup(
    app: &irq_web::WebApp,
    relative: &Path,
    text: &str,
    at: usize,
) -> Option<(PathBuf, usize, String)> {
    let (qualifier, word) = qualified_at(text, at)?;
    let feature_name = relative
        .components()
        .nth(1)?
        .as_os_str()
        .to_string_lossy()
        .into_owned();
    // A route method in its own file: what the request does.
    if qualifier.is_none()
        && let Some(route) = app
            .routes
            .iter()
            .find(|r| r.file == relative && r.method == word)
    {
        let modules = irq_web::lower(app).ok()?;
        let map = parse_json(&irq_web::map_json(app, &modules, Some(&route.feature)).ok()?)?;
        let routes = match map.path(&["features"]) {
            Some(Json::Arr(features)) => match features.first().and_then(|f| f.get("routes")) {
                Some(Json::Arr(routes)) => routes.clone(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        let entry = routes.iter().find(|r| {
            r.get("line").and_then(Json::num) == Some(route.line as f64)
                && r.get("file").and_then(Json::str)
                    == Some(&route.file.to_string_lossy().replace('\\', "/"))
        })?;
        let mut body = String::new();
        entry.write(&mut body);
        let markdown = format!(
            "**{} {}** · `auth: {}`\n\n```json\n{body}\n```",
            route.method.to_uppercase(),
            route.path,
            route.auth
        );
        return Some((route.file.clone(), route.line, markdown));
    }
    let feature = match &qualifier {
        Some(q) => app.features.iter().find(|f| &f.name == q)?,
        None => app.features.iter().find(|f| f.name == feature_name)?,
    };
    let (line, header) = definition_in(&feature.module, &word)?;
    let file = feature.origins.get(&word).cloned().or_else(|| {
        // A variant: the file of its enum.
        let e = feature
            .module
            .enums
            .iter()
            .find(|e| e.variants.iter().any(|v| v.name == word))?;
        feature.origins.get(&e.name).cloned()
    })?;
    let shown = format!(
        "# {} ({})\n{header}",
        feature.name,
        file.to_string_lossy().replace('\\', "/")
    );
    Some((file, line, format!("```irq\n{shown}\n```")))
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
                    match app_of(&uri) {
                        // A change can affect every open file of the app.
                        Some((root, _)) => {
                            let problems = irq_web::load_with(&root, &buffers(&documents, &root))
                                .err()
                                .unwrap_or_default();
                            for (other, text) in &documents {
                                if let Some((r, relative)) = app_of(other)
                                    && r == root
                                {
                                    publish(
                                        output,
                                        other,
                                        app_diagnostics(text, &relative, &problems),
                                    );
                                }
                            }
                        }
                        // In a project a change can affect the files that use this one.
                        None => {
                            let open: Vec<(String, String)> = documents
                                .iter()
                                .filter(|(other, _)| {
                                    **other == uri
                                        || (app_of(other).is_none()
                                            && project_modules(other, &documents).is_some_and(
                                                |mods| {
                                                    mods.iter().any(|(p, _, _)| file_uri(p) == uri)
                                                },
                                            ))
                                })
                                .map(|(u, t)| (u.clone(), t.clone()))
                                .collect();
                            for (other, text) in open {
                                let imports = imports_of(&other, &documents);
                                publish(output, &other, diagnostics(&text, &imports));
                            }
                        }
                    }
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
                        let formatted = if app_of(&uri).is_some() {
                            irq_parser::format_unit(text).ok()?
                        } else {
                            irq_parser::format_source(text).ok()?
                        };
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
                    if let Some((root, relative)) = app_of(&uri) {
                        let app = irq_web::load_with(&root, &buffers(&documents, &root)).ok()?;
                        let (file, def_line, markdown) =
                            app_lookup(&app, &relative, text, offset(text, line, character))?;
                        return Some(if method.ends_with("definition") {
                            let target = root.join(&file);
                            let target_text = documents
                                .get(&file_uri(&target))
                                .cloned()
                                .or_else(|| std::fs::read_to_string(&target).ok())?;
                            let (start, end) = line_range(&target_text, def_line);
                            obj(vec![
                                ("uri", Json::Str(file_uri(&target))),
                                ("range", range(&target_text, start, end)),
                            ])
                        } else {
                            obj(vec![(
                                "contents",
                                obj(vec![
                                    ("kind", Json::Str("markdown".into())),
                                    ("value", Json::Str(markdown)),
                                ]),
                            )])
                        });
                    }
                    let at = offset(text, line, character);
                    // `geo.area`: the definition is in module `geo` of the project.
                    let elsewhere = qualified_at(text, at).and_then(|(module, name)| {
                        let module = module?;
                        project_modules(&uri, &documents)?
                            .into_iter()
                            .find(|(_, _, m)| m.name == module)
                            .and_then(|(file, other, m)| {
                                definition_in(&m, &name).map(|d| (file_uri(&file), other, d))
                            })
                    });
                    let (target, target_text, (def_line, header)) = match elsewhere {
                        Some(found) => found,
                        None => {
                            let word = word_at(text, at)?;
                            (uri.clone(), text.clone(), definition(text, &word)?)
                        }
                    };
                    let (start, end) = line_range(&target_text, def_line);
                    Some(if method.ends_with("definition") {
                        obj(vec![
                            ("uri", Json::Str(target)),
                            ("range", range(&target_text, start, end)),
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
