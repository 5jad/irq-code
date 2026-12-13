//! `irq web test`: the app's IRQ tests and its HTTP cases, run in the
//! interpreter without a network.
//!
//! HTTP cases are data, in `app/<feature>/tests.http.toml`:
//!
//! ```toml
//! [[case]]
//! name = "a quote for two items"
//! request = { method = "POST", path = "/orders/quote", body = { items = [] } }
//! expect = { status = 200, body = { total = 0 } }
//! ```
//!
//! A request goes through the same URL decoding and route code as the servers
//! (`__rt_dispatch` and `dev::route`). `expect.body` matches partially: an
//! object needs only the keys it lists, an array needs the same length, and
//! every other value must be equal.

use crate::dev::{Loaded, route};
use crate::http_runtime::{__RtResponse, __rt_dispatch};
use crate::{WebApp, WebDiagnostic};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// A JSON value (also what a TOML case value becomes).
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    /// Integers only; the text keeps any size.
    Int(String),
    Str(String),
    Arr(Vec<Json>),
    /// Keys in source order.
    Obj(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn encode(&self) -> String {
        let mut out = String::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut String) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Int(n) => out.push_str(n),
            Json::Str(s) => crate::http_runtime::__rt_http_str(s, out),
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
            Json::Obj(entries) => {
                out.push('{');
                for (i, (k, v)) in entries.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    crate::http_runtime::__rt_http_str(k, out);
                    out.push(':');
                    v.write(out);
                }
                out.push('}');
            }
        }
    }
}

// ------------------------------------------------------------------ JSON

/// Parses a response body. Numbers with a fraction or exponent are refused:
/// IRQ answers integers only.
pub fn parse_json(text: &str) -> Option<Json> {
    let chars: Vec<char> = text.chars().collect();
    let mut p = Reader { chars, pos: 0 };
    p.ws();
    let value = p.json(0)?;
    p.ws();
    (p.pos == p.chars.len()).then_some(value)
}

struct Reader {
    chars: Vec<char>,
    pos: usize,
}

impl Reader {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }
    fn ws(&mut self) {
        while matches!(self.peek(), Some(' ' | '\n' | '\r' | '\t')) {
            self.pos += 1;
        }
    }
    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn word(&mut self, w: &str) -> bool {
        let end = self.pos + w.chars().count();
        if end <= self.chars.len() && self.chars[self.pos..end].iter().copied().eq(w.chars()) {
            self.pos = end;
            true
        } else {
            false
        }
    }
    /// A string in double quotes, with JSON escapes (shared by TOML basic strings).
    fn string(&mut self) -> Option<String> {
        if !self.eat('"') {
            return None;
        }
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
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'b' => out.push('\u{8}'),
                        'f' => out.push('\u{c}'),
                        'u' => {
                            let hex: String =
                                self.chars.get(self.pos..self.pos + 4)?.iter().collect();
                            self.pos += 4;
                            out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
                        }
                        _ => return None,
                    }
                }
                '\n' => return None,
                c => out.push(c),
            }
        }
    }
    fn integer(&mut self) -> Option<String> {
        let start = self.pos;
        if matches!(self.peek(), Some('-' | '+')) {
            self.pos += 1;
        }
        let digits = self.pos;
        while matches!(self.peek(), Some('0'..='9')) {
            self.pos += 1;
        }
        if self.pos == digits {
            return None;
        }
        let whole: String = self.chars[start..self.pos].iter().collect();
        // A decimal (`2.75`, for `dec` fields) is kept in its shortest form, the
        // way the server writes it, so `12.50` and `12.5` compare equal.
        let mut fraction = String::new();
        if self.eat('.') {
            while let Some(c @ '0'..='9') = self.peek() {
                fraction.push(c);
                self.pos += 1;
            }
            if fraction.is_empty() {
                return None;
            }
        }
        if matches!(self.peek(), Some('.' | 'e' | 'E')) {
            return None;
        }
        let fraction = fraction.trim_end_matches('0');
        let text = if fraction.is_empty() {
            whole
        } else {
            format!("{whole}.{fraction}")
        };
        Some(text.trim_start_matches('+').to_owned())
    }
    fn json(&mut self, depth: usize) -> Option<Json> {
        if depth > 64 {
            return None;
        }
        self.ws();
        let value = match self.peek()? {
            'n' if self.word("null") => Json::Null,
            't' if self.word("true") => Json::Bool(true),
            'f' if self.word("false") => Json::Bool(false),
            '"' => Json::Str(self.string()?),
            '[' => {
                self.pos += 1;
                let mut items = Vec::new();
                self.ws();
                if !self.eat(']') {
                    loop {
                        items.push(self.json(depth + 1)?);
                        self.ws();
                        if self.eat(']') {
                            break;
                        }
                        if !self.eat(',') {
                            return None;
                        }
                    }
                }
                Json::Arr(items)
            }
            '{' => {
                self.pos += 1;
                let mut entries = Vec::new();
                self.ws();
                if !self.eat('}') {
                    loop {
                        self.ws();
                        let k = self.string()?;
                        self.ws();
                        if !self.eat(':') {
                            return None;
                        }
                        entries.push((k, self.json(depth + 1)?));
                        self.ws();
                        if self.eat('}') {
                            break;
                        }
                        if !self.eat(',') {
                            return None;
                        }
                    }
                }
                Json::Obj(entries)
            }
            _ => Json::Int(self.integer()?),
        };
        Some(value)
    }
}

// ------------------------------------------------------------------ TOML

/// One `[[case]]` of a `tests.http.toml`.
#[derive(Debug, Clone)]
pub struct Case {
    pub name: String,
    pub line: usize,
    pub method: String,
    pub path: String,
    /// `None`: no body. A string is sent as it is; anything else as JSON.
    pub body: Option<Json>,
    pub content_type: Option<String>,
    pub status: u16,
    pub expect_body: Option<Json>,
    /// `request.token`: sent as `Authorization: Bearer ...`; `{name}` is a saved value.
    pub token: Option<String>,
    /// `save = { name = "field" }`: after the case passes, the response's
    /// top-level string `field` is kept as `{name}` for the next cases.
    pub save: Vec<(String, String)>,
    /// `request.files = { field = "path" }`: a form with files, as a browser
    /// sends it (`multipart/form-data`); the paths are relative to the app.
    pub files: Vec<(String, String)>,
    /// `job = "name"` instead of `request`: runs that job once. It answers
    /// 200 when it succeeds and 500 with `{"error": ...}` when it fails.
    pub job: Option<String>,
    /// `expect.mails = [{ to, subject, text }]`: the mail this case sent, in
    /// order; `text` is a part of the message's text.
    pub expect_mails: Option<Vec<Json>>,
}

/// Parses the TOML subset cases are written in: `[[case]]` headers, `key =
/// value` lines and `#` comments. A value is a basic string, an integer,
/// `true`/`false`, an array `[...]` or an inline table `{ k = v, ... }`.
pub fn parse_cases(text: &str) -> Result<Vec<Case>, (usize, String)> {
    let mut tables: Vec<(usize, Vec<(String, Json)>)> = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let number = index + 1;
        let line = strip_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if line == "[[case]]" {
            tables.push((number, Vec::new()));
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err((number, "expected `[[case]]` or `key = value`".into()));
        };
        let Some((_, table)) = tables.last_mut() else {
            return Err((number, "start each case with `[[case]]`".into()));
        };
        let key = key.trim();
        if !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || key.is_empty() {
            return Err((number, format!("`{key}`: a key is letters, digits and `_`")));
        }
        let mut reader = Reader {
            chars: value.trim().chars().collect(),
            pos: 0,
        };
        let parsed = toml_value(&mut reader, 0)
            .filter(|_| {
                reader.ws();
                reader.pos == reader.chars.len()
            })
            .ok_or_else(|| (number, format!("`{key}`: not a valid value")))?;
        if table.iter().any(|(k, _)| k == key) {
            return Err((number, format!("`{key}` is given twice")));
        }
        table.push((key.to_owned(), parsed));
    }
    tables
        .into_iter()
        .map(|(line, table)| case_of(line, Json::Obj(table)).map_err(|m| (line, m)))
        .collect()
}

/// Removes a `#` comment that is not inside a string.
fn strip_comment(line: &str) -> &str {
    let mut in_string = false;
    let mut escaped = false;
    for (i, c) in line.char_indices() {
        match c {
            '\\' if in_string => escaped = !escaped,
            '"' if !escaped => in_string = !in_string,
            '#' if !in_string => return &line[..i],
            _ => escaped = false,
        }
        if c != '\\' {
            escaped = false;
        }
    }
    line
}

fn toml_value(r: &mut Reader, depth: usize) -> Option<Json> {
    if depth > 64 {
        return None;
    }
    r.ws();
    Some(match r.peek()? {
        '"' => Json::Str(r.string()?),
        't' if r.word("true") => Json::Bool(true),
        'f' if r.word("false") => Json::Bool(false),
        '[' => {
            r.pos += 1;
            let mut items = Vec::new();
            loop {
                r.ws();
                if r.eat(']') {
                    break;
                }
                items.push(toml_value(r, depth + 1)?);
                r.ws();
                if r.eat(']') {
                    break;
                }
                if !r.eat(',') {
                    return None;
                }
            }
            Json::Arr(items)
        }
        '{' => {
            r.pos += 1;
            let mut entries: Vec<(String, Json)> = Vec::new();
            r.ws();
            if !r.eat('}') {
                loop {
                    r.ws();
                    let key = if r.peek() == Some('"') {
                        r.string()?
                    } else {
                        let start = r.pos;
                        while matches!(r.peek(), Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == '-')
                        {
                            r.pos += 1;
                        }
                        r.chars[start..r.pos].iter().collect()
                    };
                    if key.is_empty() || entries.iter().any(|(k, _)| *k == key) {
                        return None;
                    }
                    r.ws();
                    if !r.eat('=') {
                        return None;
                    }
                    entries.push((key, toml_value(r, depth + 1)?));
                    r.ws();
                    if r.eat('}') {
                        break;
                    }
                    if !r.eat(',') {
                        return None;
                    }
                }
            }
            Json::Obj(entries)
        }
        _ => Json::Int(r.integer()?),
    })
}

/// Checks a case's keys strictly: unknown keys are errors, not ignored.
fn case_of(line: usize, table: Json) -> Result<Case, String> {
    let only = |value: &Json, what: &str, allowed: &[&str]| -> Result<(), String> {
        let Json::Obj(entries) = value else {
            return Err(format!("`{what}` is a table: `{what} = {{ ... }}`"));
        };
        match entries.iter().find(|(k, _)| !allowed.contains(&k.as_str())) {
            Some((k, _)) => Err(format!(
                "`{what}.{k}` is not known; use {}",
                allowed.join(", ")
            )),
            None => Ok(()),
        }
    };
    only(
        &table,
        "case",
        &["name", "request", "job", "expect", "save"],
    )?;
    let text = |value: Option<&Json>, what: &str| -> Result<String, String> {
        match value {
            Some(Json::Str(s)) => Ok(s.clone()),
            _ => Err(format!("`{what}` is a string")),
        }
    };
    let name = text(table.get("name"), "name")?;
    let job = match (table.get("job"), table.get("request")) {
        (Some(job), None) => Some(text(Some(job), "job")?),
        (Some(_), Some(_)) => return Err("a case has `request` or `job`, not both".into()),
        (None, _) => None,
    };
    let empty = Json::Obj(vec![
        ("method".into(), Json::Str("POST".into())),
        ("path".into(), Json::Str("/".into())),
    ]);
    let request = match &job {
        Some(_) => &empty,
        None => table
            .get("request")
            .ok_or("a case needs `request` (or `job`)")?,
    };
    only(
        request,
        "request",
        &["method", "path", "body", "content_type", "token", "files"],
    )?;
    let method = text(request.get("method"), "request.method")?.to_ascii_uppercase();
    if !["GET", "POST", "PUT", "PATCH", "DELETE"].contains(&method.as_str()) {
        return Err(format!(
            "`request.method` `{method}`: GET, POST, PUT, PATCH or DELETE"
        ));
    }
    let path = text(request.get("path"), "request.path")?;
    if !path.starts_with('/') {
        return Err("`request.path` starts with `/`".into());
    }
    let content_type = match request.get("content_type") {
        None => None,
        some => Some(text(some, "request.content_type")?),
    };
    let token = match request.get("token") {
        None => None,
        some => Some(text(some, "request.token")?),
    };
    let files = match request.get("files") {
        None => Vec::new(),
        Some(Json::Obj(entries)) => {
            let files = entries
                .iter()
                .map(|(field, path)| match path {
                    Json::Str(path)
                        if !path.is_empty()
                            && !path.starts_with(['/', '\\'])
                            && !path.split(['/', '\\']).any(|p| p == "..") =>
                    {
                        Ok((field.clone(), path.clone()))
                    }
                    _ => Err(format!(
                        "`request.files.{field}` is a file's path inside the app, such as \"tests/photo.png\""
                    )),
                })
                .collect::<Result<Vec<_>, String>>()?;
            if content_type.is_some() {
                return Err(
                    "a request with `files` is a form with files: leave out `content_type`".into(),
                );
            }
            match request.get("body") {
                None => {}
                Some(Json::Obj(fields))
                    if fields.iter().all(|(_, v)| matches!(v, Json::Str(_))) => {}
                Some(_) => {
                    return Err(
                        "with `files`, `body` holds the form's text fields: `body = { title = \"Sunset\" }`"
                            .into(),
                    );
                }
            }
            files
        }
        Some(_) => {
            return Err(
                "`request.files` is a table: `files = { file = \"tests/photo.png\" }`".into(),
            );
        }
    };
    let save = match table.get("save") {
        None => Vec::new(),
        Some(Json::Obj(entries)) => entries
            .iter()
            .map(|(name, field)| match field {
                Json::Str(field) => Ok((name.clone(), field.clone())),
                _ => Err(format!(
                    "`save.{name}` names a response field: `{name} = \"field\"`"
                )),
            })
            .collect::<Result<_, String>>()?,
        Some(_) => return Err("`save` is a table: `save = { token = \"token\" }`".into()),
    };
    let expect = table.get("expect").ok_or("a case needs `expect`")?;
    only(expect, "expect", &["status", "body", "mails"])?;
    let expect_mails = match expect.get("mails") {
        None => None,
        Some(Json::Arr(mails)) => {
            for mail in mails {
                only(mail, "expect.mails[]", &["to", "subject", "text"])?;
            }
            Some(mails.clone())
        }
        Some(_) => {
            return Err("`expect.mails` is a list: `mails = [{ to = \"ada@example.com\", subject = \"Hello\" }]`".into());
        }
    };
    let status = match expect.get("status") {
        Some(Json::Int(n)) => n
            .parse::<u16>()
            .ok()
            .filter(|s| (100..=599).contains(s))
            .ok_or("`expect.status` is 100..599")?,
        _ => return Err("a case needs `expect.status`".into()),
    };
    Ok(Case {
        name,
        line,
        method,
        path,
        body: request.get("body").cloned(),
        content_type,
        status,
        expect_body: expect.get("body").cloned(),
        token,
        save,
        files,
        job,
        expect_mails,
    })
}

/// Where `actual` differs from `expected` (partial match), as `field: why`.
pub fn mismatch(expected: &Json, actual: &Json, at: &str) -> Option<String> {
    let here = if at.is_empty() {
        "body".to_owned()
    } else {
        at.to_owned()
    };
    match (expected, actual) {
        (Json::Obj(want), Json::Obj(_)) => want.iter().find_map(|(k, v)| {
            let path = if at.is_empty() {
                k.clone()
            } else {
                format!("{at}.{k}")
            };
            match actual.get(k) {
                Some(got) => mismatch(v, got, &path),
                None => Some(format!("{path}: missing")),
            }
        }),
        (Json::Arr(want), Json::Arr(got)) => {
            if want.len() != got.len() {
                return Some(format!(
                    "{here}: expected {} items, got {}",
                    want.len(),
                    got.len()
                ));
            }
            want.iter()
                .zip(got)
                .enumerate()
                .find_map(|(i, (w, g))| mismatch(w, g, &format!("{at}[{i}]")))
        }
        (w, g) if w == g => None,
        (w, g) => Some(format!(
            "{here}: expected {}, got {}",
            w.encode(),
            g.encode()
        )),
    }
}

// ------------------------------------------------------------------ running

/// One HTTP case's outcome.
#[derive(Debug, Clone)]
pub struct CaseResult {
    pub name: String,
    pub file: PathBuf,
    pub line: usize,
    /// `None` when it passed.
    pub failure: Option<String>,
    /// The route that answered (`GET /products/:id`) and the status it gave.
    pub route: Option<String>,
    pub status: u16,
}

/// Every route and declared error with no case that reaches it.
#[derive(Debug, Clone)]
pub struct Uncovered {
    pub route: String,
    pub file: PathBuf,
    pub missing: Vec<String>,
}

type Cleanup = Box<dyn Fn()>;

/// A new, empty database for one test file or one `db: fresh` test: a
/// temporary SQLite file, or a new PostgreSQL schema. The cleanup removes it.
fn fresh_target(
    app: &WebApp,
    file: &Path,
) -> Result<(crate::dev::DbTarget, Cleanup), Vec<WebDiagnostic>> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = format!("irq_web_test_{}_{n}", std::process::id());
    match crate::dev::database_target(app, &app.root)? {
        crate::dev::DbTarget::Postgres(url) => {
            match crate::db_runtime::__rt_pg_fresh_schema(&url, &name) {
                Ok(fresh) => Ok((
                    crate::dev::DbTarget::Postgres(fresh),
                    Box::new(move || crate::db_runtime::__rt_pg_drop_schema(&url, &name)),
                )),
                Err(e) => Err(vec![WebDiagnostic::web(Some(file.to_owned()), None, e)]),
            }
        }
        crate::dev::DbTarget::File(_) => {
            let path = std::env::temp_dir().join(format!("{name}.db"));
            let db = path.clone();
            let remove = move || {
                for suffix in ["", "-wal", "-shm"] {
                    let _ = std::fs::remove_file(format!("{}{suffix}", db.display()));
                }
            };
            remove();
            Ok((crate::dev::DbTarget::File(path), Box::new(remove)))
        }
    }
}

/// Runs one IRQ `test` with `db: fresh`: a new database with the app's
/// migrations, inside a transaction that is rolled back afterwards.
pub fn run_db_test(
    app: &WebApp,
    modules: &[irq_hir::Module],
    test: &crate::AppTest,
    steps: u64,
) -> Result<irq_interp::Outcome, String> {
    let loaded = Loaded {
        app: app.clone(),
        modules: modules.to_vec(),
    };
    let (target, cleanup) = fresh_target(app, &test.file).map_err(|e| {
        e.into_iter()
            .map(|d| d.message)
            .collect::<Vec<_>>()
            .join("; ")
    })?;
    let result = (|| {
        crate::dev::open_database(&loaded, &target).map_err(|e| {
            e.into_iter()
                .map(|d| d.message)
                .collect::<Vec<_>>()
                .join("; ")
        })?;
        crate::db_runtime::__rt_db_begin(true)?;
        let mut host = crate::dev::host();
        let outcome = irq_interp::call_with_db(
            modules,
            test.feature,
            &test.function,
            vec![irq_interp::Value::Cap("Db".into())],
            steps,
            &mut host,
        );
        crate::db_runtime::__rt_db_end(false);
        Ok(outcome)
    })();
    cleanup();
    result
}

/// Reads every feature's `tests.http.toml` and runs its cases.
pub fn run_http_cases(
    app: &WebApp,
    modules: &[irq_hir::Module],
) -> Result<(Vec<CaseResult>, Vec<Uncovered>), Vec<WebDiagnostic>> {
    let loaded = Loaded {
        app: app.clone(),
        modules: modules.to_vec(),
    };
    let mut problems = Vec::new();
    let mut results = Vec::new();
    for feature in &app.features {
        let file = Path::new("app").join(&feature.name).join("tests.http.toml");
        let Ok(text) = std::fs::read_to_string(app.root.join(&file)) else {
            continue;
        };
        let cases = match parse_cases(&text) {
            Ok(cases) => cases,
            Err((line, message)) => {
                problems.push(WebDiagnostic::web(Some(file.clone()), Some(line), message));
                continue;
            }
        };
        // Each file's cases share one fresh database, in order: a case can
        // create what the next one reads. With PostgreSQL that is a fresh
        // schema, dropped afterwards.
        // A fresh database: nothing kept from the previous file.
        crate::http_runtime::__rt_cache_clear();
        let (target, cleanup) = match fresh_target(app, &file) {
            Ok(fresh) => fresh,
            Err(mut e) => {
                problems.append(&mut e);
                continue;
            }
        };
        // Files saved by these cases go to a folder of their own, removed after.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let uploads = std::env::temp_dir().join(format!(
            "irq_web_test_uploads_{}_{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        *crate::dev::UPLOADS_DIR
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(uploads.clone());
        // And mail to an outbox of their own: `expect.mails` reads it.
        let outbox = uploads.with_extension("outbox");
        *crate::dev::OUTBOX_DIR
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(outbox.clone());
        if let Err(mut e) = crate::dev::open_database(&loaded, &target) {
            problems.append(&mut e);
            cleanup();
            continue;
        }
        let mut saved = std::collections::BTreeMap::new();
        let mut read = BTreeSet::new();
        for case in cases {
            let mut result = run_case(&loaded, &case, &file, &mut saved);
            let mails = new_mails(&outbox, &mut read);
            if result.failure.is_none()
                && let Some(expected) = &case.expect_mails
            {
                result.failure = mails_mismatch(expected, &mails);
            }
            results.push(result);
        }
        let _ = std::fs::remove_dir_all(&uploads);
        let _ = std::fs::remove_dir_all(&outbox);
        cleanup();
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok((results.clone(), coverage(app, modules, &results)))
}

/// A sent message as a test sees it: (to, subject, text).
type Mail = (String, String, String);

fn base64_decode(text: &str) -> Vec<u8> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let digits: Vec<u8> = text.bytes().filter_map(value).collect();
    let mut out = Vec::new();
    for chunk in digits.chunks(4) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, d)| n | (u32::from(*d) << (18 - 6 * i)));
        for i in 0..chunk.len().saturating_sub(1) {
            out.push((n >> (16 - 8 * i)) as u8);
        }
    }
    out
}

/// The messages written to the outbox since the last look, oldest first.
fn new_mails(outbox: &Path, read: &mut BTreeSet<String>) -> Vec<Mail> {
    let mut names: Vec<String> = std::fs::read_dir(outbox)
        .map(|d| {
            d.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.ends_with(".eml"))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let mut mails = Vec::new();
    for name in names {
        if !read.insert(name.clone()) {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(outbox.join(&name)) else {
            continue;
        };
        let (head, body) = content.split_once("\r\n\r\n").unwrap_or((&content, ""));
        let header = |key: &str| {
            head.split("\r\n")
                .find_map(|l| l.strip_prefix(key))
                .unwrap_or("")
                .to_owned()
        };
        let subject = header("Subject: ");
        let subject = subject
            .strip_prefix("=?UTF-8?B?")
            .and_then(|s| s.strip_suffix("?="))
            .map(|b| String::from_utf8_lossy(&base64_decode(b)).into_owned())
            .unwrap_or(subject);
        let text = String::from_utf8_lossy(&base64_decode(body)).replace("\r\n", "\n");
        mails.push((header("X-Irq-Envelope-To: "), subject, text));
    }
    mails
}

/// How the mail a case sent differs from `expect.mails`, if it does.
fn mails_mismatch(expected: &[Json], sent: &[Mail]) -> Option<String> {
    if expected.len() != sent.len() {
        return Some(format!(
            "expected {} mail(s), the case sent {}: {:?}",
            expected.len(),
            sent.len(),
            sent.iter()
                .map(|(to, subject, _)| format!("{to}: {subject}"))
                .collect::<Vec<_>>()
        ));
    }
    for (i, (want, (to, subject, text))) in expected.iter().zip(sent).enumerate() {
        let field = |key: &str| match want.get(key) {
            Some(Json::Str(v)) => Some(v.clone()),
            _ => None,
        };
        if let Some(want) = field("to").filter(|w| w != to) {
            return Some(format!("mails[{i}].to: expected {want:?}, got {to:?}"));
        }
        if let Some(want) = field("subject").filter(|w| w != subject) {
            return Some(format!(
                "mails[{i}].subject: expected {want:?}, got {subject:?}"
            ));
        }
        if let Some(want) = field("text").filter(|w| !text.contains(w.as_str())) {
            return Some(format!(
                "mails[{i}].text does not contain {want:?}: {text:?}"
            ));
        }
    }
    None
}

/// `text` with each `{name}` replaced by a saved value.
fn fill(text: &str, saved: &std::collections::BTreeMap<String, String>) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        let name = &rest[open + 1..open + close];
        let value = saved
            .get(name)
            .ok_or_else(|| format!("`{{{name}}}` was not saved by an earlier case"))?;
        out.push_str(&rest[..open]);
        out.push_str(value);
        rest = &rest[open + close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

fn run_case(
    loaded: &Loaded,
    case: &Case,
    file: &Path,
    saved: &mut std::collections::BTreeMap<String, String>,
) -> CaseResult {
    let failed = |why: String| CaseResult {
        name: case.name.clone(),
        file: file.to_owned(),
        line: case.line,
        failure: Some(why),
        route: None,
        status: 0,
    };
    let (path, bearer) = match (
        fill(&case.path, saved),
        case.token.as_deref().map(|t| fill(t, saved)).transpose(),
    ) {
        (Ok(path), Ok(bearer)) => (path, bearer),
        (Err(e), _) | (_, Err(e)) => return failed(e),
    };
    let body = match &case.body {
        None => String::new(),
        Some(Json::Str(raw)) => raw.clone(),
        Some(json) => json.encode(),
    };
    let media = match &case.content_type {
        Some(t) => t
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase(),
        None => "application/json".to_owned(),
    };
    // A job: run once, as the server's scheduler runs it.
    if let Some(job) = &case.job {
        let response = match crate::dev::run_job(loaded, job) {
            Ok(()) => __RtResponse::json(200, "{}".into()),
            Err(why) => __RtResponse::error(500, &why, None),
        };
        return finish(case, file, saved, response, Some(format!("job {job}")));
    }
    // A form with files: its files go through the same checks as on a server.
    let (body, media) = if case.files.is_empty() {
        (body, media)
    } else {
        let texts: Vec<(String, String)> = match &case.body {
            Some(Json::Obj(fields)) => fields
                .iter()
                .map(|(k, v)| match v {
                    Json::Str(v) => (k.clone(), v.clone()),
                    other => (k.clone(), other.encode()),
                })
                .collect(),
            _ => Vec::new(),
        };
        let mut files = Vec::new();
        for (field, path) in &case.files {
            match std::fs::read(loaded.app.root.join(path)) {
                Ok(bytes) => {
                    let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
                    files.push((field.clone(), name, bytes));
                }
                Err(e) => return failed(format!("request.files.{field}: {path}: {e}")),
            }
        }
        match crate::http_runtime::__rt_accept_form(&texts, &files) {
            Ok(body) => (body, "multipart/form-data".to_owned()),
            Err(response) => {
                return finish(case, file, saved, response, None);
            }
        }
    };
    let answered = std::sync::Mutex::new(None);
    let router = |method: &str,
                  segs: &[String],
                  query: &[(String, String)],
                  body: &str,
                  media: &str,
                  bearer: Option<&str>| {
        let (response, which) = route(loaded, method, segs, query, body, media, bearer);
        *answered.lock().unwrap_or_else(|e| e.into_inner()) = which;
        response
    };
    let response = __rt_dispatch(
        &case.method,
        &path,
        &body,
        &media,
        bearer.as_deref(),
        &router,
    );
    // Saves of this request's files happen only when it succeeded.
    crate::http_runtime::__rt_request_done(response.status < 400);
    let which = answered.into_inner().unwrap_or_else(|e| e.into_inner());
    let route_label = which.map(|i| {
        let r = &loaded.app.routes[i];
        format!("{} {}", r.method.to_uppercase(), r.path)
    });
    finish(case, file, saved, response, route_label)
}

/// Compares the answer with `expect` and keeps what `save` names.
fn finish(
    case: &Case,
    file: &Path,
    saved: &mut std::collections::BTreeMap<String, String>,
    response: __RtResponse,
    route_label: Option<String>,
) -> CaseResult {
    let mut failure = None;
    if response.status != case.status {
        failure = Some(format!(
            "expected status {}, got {} {}",
            case.status, response.status, response.body
        ));
    } else if let Some(expected) = &case.expect_body {
        failure = match parse_json(&response.body) {
            None => Some(format!("the response is not JSON: {:?}", response.body)),
            Some(actual) => mismatch(expected, &actual, ""),
        };
    }
    if failure.is_none() && !case.save.is_empty() {
        let body = parse_json(&response.body);
        for (name, field) in &case.save {
            match body.as_ref().and_then(|b| b.get(field)) {
                Some(Json::Str(value)) => {
                    saved.insert(name.clone(), value.clone());
                }
                _ => {
                    failure = Some(format!(
                        "cannot save `{name}`: the response has no string `{field}`"
                    ));
                    break;
                }
            }
        }
    }
    CaseResult {
        name: case.name.clone(),
        file: file.to_owned(),
        line: case.line,
        failure,
        route: route_label,
        status: response.status,
    }
}

/// Routes no case reached, and declared errors no case got.
fn coverage(app: &WebApp, modules: &[irq_hir::Module], results: &[CaseResult]) -> Vec<Uncovered> {
    let reached: BTreeSet<(String, u16)> = results
        .iter()
        .filter_map(|r| r.route.clone().map(|route| (route, r.status)))
        .collect();
    let mut out = Vec::new();
    for r in &app.routes {
        let label = format!("{} {}", r.method.to_uppercase(), r.path);
        let mut missing = Vec::new();
        if !reached.iter().any(|(route, _)| *route == label) {
            missing.push("no case".to_owned());
        } else {
            let index = app
                .features
                .iter()
                .position(|f| f.name == r.feature)
                .expect("loaded feature");
            for (name, code) in crate::map::statuses(modules, index, &r.errors) {
                // A database failure is not something a case can ask for.
                if name == "DbError" {
                    continue;
                }
                if !reached.contains(&(label.clone(), code)) {
                    missing.push(format!("err({name}) {code}"));
                }
            }
        }
        if !missing.is_empty() {
            out.push(Uncovered {
                route: label,
                file: r.file.clone(),
                missing,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cases_parse_strictly() {
        let cases = parse_cases(
            "# quotes\n[[case]]\nname = \"one # not a comment\"\nrequest = { method = \"post\", path = \"/a\", body = { items = [1, -2, { x = true }] } }\nexpect = { status = 200, body = { total = 0 } } # ok\n",
        )
        .unwrap();
        assert_eq!(cases[0].name, "one # not a comment");
        assert_eq!(cases[0].method, "POST");
        assert_eq!(
            cases[0].body.as_ref().unwrap().encode(),
            "{\"items\":[1,-2,{\"x\":true}]}"
        );
        for bad in [
            "name = \"x\"\n",
            "[[case]]\nname = \"x\"\nrequest = { method = \"GET\", path = \"/\" }\nexpect = { status = 200 }\nuser = \"alice\"\n",
            "[[case]]\nname = \"x\"\nrequest = { method = \"GET\", path = \"/\" }\nexpect = { status = 200, headers = {} }\n",
            "[[case]]\nname = \"x\"\nrequest = { method = \"GET\", path = \"/\" }\nexpect = { status = 1.5 }\n",
            "[[case]]\nname = \"x\"\nname = \"y\"\n",
        ] {
            assert!(parse_cases(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn bodies_match_partially() {
        let j = |t: &str| parse_json(t).unwrap();
        assert_eq!(mismatch(&j(r#"{"a":1}"#), &j(r#"{"a":1,"b":2}"#), ""), None);
        assert_eq!(
            mismatch(&j(r#"{"a":{"b":[1,2]}}"#), &j(r#"{"a":{"b":[1,3]}}"#), ""),
            Some("a.b[1]: expected 2, got 3".into())
        );
        assert_eq!(
            mismatch(&j(r#"[1]"#), &j(r#"[1,2]"#), ""),
            Some("body: expected 1 items, got 2".into())
        );
        assert_eq!(
            mismatch(&j(r#"{"c":1}"#), &j(r#"{}"#), ""),
            Some("c: missing".into())
        );
    }
}
