//! Generates the server program: the features (via the Rust backend), one handler
//! per route, and a small HTTP/1.1 server on the standard library.
//!
//! Request handling, in order (docs/framework/04-architecture.md §3):
//! limits (413/431/408) → route match (404/405) → path parameters (404 when not of
//! the declared type) → query (400) → JSON body (415/400) → the IRQ function →
//! `ok` = 200 with JSON (204 for `()`), `err(Name)` = the feature's `status`,
//! trap = 500 without details (logged on stderr). Every response closes the
//! connection and carries `Content-Type: application/json` and `nosniff`.

use crate::{Input, Route, WebApp};
use std::fmt::Write as _;

/// Rust path of an item of feature `feature` (naming of `irq-codegen-rust`).
fn function_path(feature: &str, name: &str) -> String {
    format!("__irqm_{feature}::__irq_{name}")
}

fn struct_path(feature: &str, name: &str) -> String {
    format!("__irqm_{feature}::__irqs_{name}")
}

fn rust_scalar(ty: &str) -> &'static str {
    match ty {
        "i32" => "i32",
        "i64" => "i64",
        "u32" => "u32",
        "u64" => "u64",
        "bool" => "bool",
        _ => "String",
    }
}

/// Converts one raw string to `ty` (str, bool or an integer), or `on_error`.
fn parse_scalar(raw: &str, ty: &str, on_error: &str) -> String {
    match ty {
        "str" => format!("{raw}.to_string()"),
        "dec" => {
            format!("match __rt_dec_parse(&{raw}) {{ Some(v) => IrqDec(v), None => {on_error} }}")
        }
        "f64" => {
            format!("match __rt_f64_parse(&{raw}) {{ Some(v) => IrqF64(v), None => {on_error} }}")
        }
        "bool" => format!(
            "match {raw}.as_str() {{ \"true\" => true, \"false\" => false, _ => {on_error} }}"
        ),
        other => format!(
            "match {raw}.parse::<{}>() {{ Ok(v) => v, Err(_) => {on_error} }}",
            rust_scalar(other)
        ),
    }
}

fn emit_handler(index: usize, route: &Route, out: &mut String) {
    let f = &route.feature;
    let prefix = route
        .function
        .rsplit_once('_')
        .map(|(p, _)| p.to_owned())
        .unwrap_or_default(); // `__r<i>`
    writeln!(
        out,
        "fn __handle_{index}(params: &[String], query: &[(String, String)], body: &str, media: &str, bearer: Option<&str>) -> __RtResponse {{"
    )
    .unwrap();
    // The rate limit (built servers only), then who may call it (the same
    // step as `dev::handle`).
    if route.limited() {
        out.push_str("    if __rt_rate_limited() { return __rt_too_many(); }\n");
    }
    if route.auth != "none" {
        let label = format!("{} {}", route.method.to_uppercase(), route.path);
        writeln!(
            out,
            "    let __user = match __rt_authorize({:?}, bearer) {{ Ok(u) => u, Err(401) => return __RtResponse::error(401, \"Unauthorized\", None), Err(403) => return __RtResponse::error(403, \"Forbidden\", None), Err(_) => return __rt_trap(\"the session store failed\", {label:?}) }};",
            route.auth
        )
        .unwrap();
    } else {
        out.push_str("    let _ = bearer;\n");
    }
    // A field of a newtype is read as its base, then built by its constructor.
    let read = |raw: &str, ty: &str, on_error: &str| -> String {
        match route.newtype(ty) {
            None => parse_scalar(raw, ty, on_error),
            Some(n) => {
                let base = parse_scalar(raw, &n.base, on_error);
                let built = function_path(&n.feature, &n.name);
                if n.checked {
                    format!("match {built}({base}) {{ Ok(Ok(v)) => v, _ => {on_error} }}")
                } else {
                    format!("match {built}({base}) {{ Ok(v) => v, Err(_) => {on_error} }}")
                }
            }
        }
    };
    let mut args = Vec::new();
    for (name, input) in &route.inputs {
        match input {
            Input::Path(fields) => {
                let mut values = Vec::new();
                let params: Vec<&str> = route
                    .segments
                    .iter()
                    .filter_map(|s| s.as_ref().err().map(String::as_str))
                    .collect();
                for (field, ty) in fields {
                    let at = params.iter().position(|p| p == field).unwrap_or(0);
                    values.push(format!(
                        "__irq_{field}: {}",
                        read(
                            &format!("params[{at}]"),
                            ty,
                            "return __RtResponse::error(404, \"NotFound\", None)"
                        )
                    ));
                }
                writeln!(
                    out,
                    "    let __path = {} {{ {} }};",
                    struct_path(f, &format!("{prefix}_Path")),
                    values.join(", ")
                )
                .unwrap();
                args.push("__path".to_owned());
            }
            Input::Query(fields) => {
                let known: Vec<String> = fields.iter().map(|(n, _)| format!("\"{n}\"")).collect();
                writeln!(
                    out,
                    "    for (k, _) in query {{ if ![{}].contains(&k.as_str()){} {{ return __RtResponse::error(400, \"InvalidData\", Some(k)); }} }}",
                    known.join(", "),
                    if route.takes_lang() { " && k != \"lang\"" } else { "" }
                )
                .unwrap();
                let mut values = Vec::new();
                for (field, ty) in fields {
                    let bad = format!(
                        "return __RtResponse::error(400, \"InvalidData\", Some(\"{field}\"))"
                    );
                    let lookup = format!(
                        "{{ let mut found = query.iter().filter(|(k, _)| k == \"{field}\"); let first = found.next(); if found.next().is_some() {{ {bad} }} first.map(|(_, v)| v.clone()) }}"
                    );
                    let value = match irq_ast::opt_element(ty) {
                        Some(inner) => format!(
                            "match {lookup} {{ Some(raw) => Some({}), None => None }}",
                            read("raw", inner, &bad)
                        ),
                        None => format!(
                            "match {lookup} {{ Some(raw) => {}, None => {bad} }}",
                            read("raw", ty, &bad)
                        ),
                    };
                    values.push(format!("__irq_{field}: {value}"));
                }
                writeln!(
                    out,
                    "    let __query = {} {{ {} }};",
                    struct_path(f, &format!("{prefix}_Query")),
                    values.join(", ")
                )
                .unwrap();
                args.push("__query".to_owned());
            }
            Input::Payload(fields) => {
                let path = struct_path(f, &format!("{prefix}_Payload"));
                // An HTML form, with the rules of `dev::form_payload`.
                let form = if crate::dev::form_fields(fields, &route.newtype_names()) {
                    let known: Vec<String> = fields.iter().map(|(n, _)| format!("\"{n}\"")).collect();
                    let mut values = Vec::new();
                    for (field, ty) in fields {
                        let bad = format!(
                            "return __RtResponse::error(400, \"InvalidData\", Some(\"{field}\"))"
                        );
                        let lookup = format!(
                            "{{ let mut found = __form.iter().filter(|(k, _)| k == \"{field}\"); let first = found.next(); if found.next().is_some() {{ {bad} }} first.map(|(_, v)| v.clone()) }}"
                        );
                        let flag = |raw: &str| {
                            format!(
                                "match {raw}.as_str() {{ \"on\" | \"true\" => true, \"false\" => false, _ => {bad} }}"
                            )
                        };
                        // A file field holds a handle the server made for this request.
                        let value = match irq_ast::opt_element(ty) {
                            Some("Upload") => format!(
                                "match {lookup} {{ None => None, Some(raw) if raw.is_empty() => None, Some(raw) => Some(if __rt_upload_known(&raw) {{ raw }} else {{ {bad} }}) }}"
                            ),
                            None if ty == "Upload" => format!(
                                "match {lookup} {{ Some(raw) if __rt_upload_known(&raw) => raw, _ => {bad} }}"
                            ),
                            Some(inner) => format!(
                                "match {lookup} {{ None => None, Some(raw) if raw.is_empty() => None, Some(raw) => Some({}) }}",
                                if inner == "bool" { flag("raw") } else { read("raw", inner, &bad) }
                            ),
                            None if ty == "bool" => {
                                format!("match {lookup} {{ None => false, Some(raw) => {} }}", flag("raw"))
                            }
                            None => format!(
                                "match {lookup} {{ Some(raw) => {}, None => {bad} }}",
                                read("raw", ty, &bad)
                            ),
                        };
                        values.push(format!("__irq_{field}: {value}"));
                    }
                    format!(
                        "if media == \"application/x-www-form-urlencoded\" || media == \"multipart/form-data\" {{ let __form = match __rt_form(body) {{ Some(f) => f, None => return __RtResponse::error(400, \"InvalidData\", None) }}; for (k, _) in &__form {{ if ![{}].contains(&k.as_str()) {{ return __RtResponse::error(400, \"InvalidData\", Some(k)); }} }} {path} {{ {} }} }} else ",
                        known.join(", "),
                        values.join(", ")
                    )
                } else {
                    String::new()
                };
                // A payload with files never comes as JSON: a handle cannot be typed in.
                let form = if crate::dev::takes_files(fields) {
                    format!(
                        "if media != \"multipart/form-data\" {{ return __RtResponse::error(415, \"UnsupportedMediaType\", None); }} else {form}"
                    )
                } else {
                    form
                };
                writeln!(
                    out,
                    "    let __payload: {path} = {form}if media == \"application/json\" {{ match __rt_json_decode(body) {{ Ok(v) => v, Err(_) => {{ let at = __rt_json_error_path(); return __RtResponse::error(400, \"InvalidData\", if at.is_empty() {{ None }} else {{ Some(&at) }}); }} }} }} else {{ return __RtResponse::error(415, \"UnsupportedMediaType\", None); }};"
                )
                .unwrap();
                args.push("__payload".to_owned());
            }
            Input::Capability(cap) if cap == "CurrentUser" => args.push(
                "{ let (id, roles, session) = __user.clone().unwrap_or_default(); IrqCurrentUser { id, roles, session } }".to_owned(),
            ),
            Input::Capability(cap) => args.push(format!("Irq{cap}")),
            Input::Lang => args.push(format!(
                "match {}(__rt_language(query, __LANGUAGES)) {{ Ok(v) => v, Err(_) => return __rt_trap(\"the language could not be chosen\", {:?}) }}",
                function_path(crate::i18n::FEATURE, "pick"),
                route.path
            )),
        }
        let _ = name;
    }
    let call = format!("{}({})", function_path(f, &route.function), args.join(", "));
    let label = format!("{} {}", route.method.to_uppercase(), route.path);
    // A route with `db: Db` runs in one transaction: `ok` commits, `err` and
    // traps roll back (the same steps as `dev::handle`).
    let call = if route.uses_db() {
        let ok = if route.errors.is_empty() {
            "Ok(_)"
        } else {
            "Ok(Ok(_))"
        };
        writeln!(
            out,
            "    if let Err(e) = __rt_db_begin({}) {{ return __rt_trap(&format!(\"database: {{}}\", e), \"{label}\"); }}\n    let __result = {call};\n    if !__rt_db_end(matches!(__result, {ok})) {{ return __rt_trap(\"database: the commit failed\", \"{label}\"); }}",
            route.writes_db
        )
        .unwrap();
        "__result".to_owned()
    } else {
        call
    };
    let ok = if route.output == "()" {
        "__RtResponse::no_content()".to_owned()
    } else if route.output == "Html" {
        "__RtResponse::html(200, v)".to_owned()
    } else if route.output == "Redirect" {
        "__RtResponse::redirect(&v)".to_owned()
    } else if route.output == "Download" {
        "__rt_upload_response(&v)".to_owned()
    } else if route.output == "EventStream" {
        "__rt_event_stream(&v)".to_owned()
    } else {
        "__RtResponse::json(200, __rt_json_encode(&v))".to_owned()
    };
    if route.errors.is_empty() {
        writeln!(
            out,
            "    match {call} {{\n        Ok(v) => {{ let _ = &v; {ok} }}\n        Err(t) => __rt_trap(&format!(\"{{:?}}\", t), \"{label}\"),\n    }}\n}}\n"
        )
        .unwrap();
    } else {
        writeln!(
            out,
            "    match {call} {{\n        Ok(Ok(v)) => {{ let _ = &v; {ok} }}\n        Ok(Err(e)) => __RtResponse::failure(__status_{f}(&e), &format!(\"{{:?}}\", e), e.message.as_deref()),\n        Err(t) => __rt_trap(&format!(\"{{:?}}\", t), \"{label}\"),\n    }}\n}}\n"
        )
        .unwrap();
    }
}

/// The whole server program: `irq web build` compiles it with `rustc`.
pub fn emit_server(app: &WebApp, modules: &[irq_hir::Module]) -> Result<String, String> {
    let mut out = irq_codegen_rust::emit_project(modules).map_err(|e| e.to_string())?;
    out.push_str(HTTP_RUNTIME);
    let database = crate::needs_native(app, modules);
    if database {
        out.push_str(DB_RUNTIME);
    }
    // Declared error -> HTTP status, through each feature's `status`.
    for feature in app.features.iter().filter(|f| f.has_status) {
        let names: Vec<String> = app
            .routes
            .iter()
            .filter(|r| r.feature == feature.name)
            .flat_map(|r| r.errors.iter().cloned())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let arms: Vec<String> = names
            .iter()
            .map(|n| {
                format!(
                    "IrqErrorKind::{n} => __irqm_{0}::__irqe_Error::__irqv_{n}",
                    feature.name
                )
            })
            .collect();
        writeln!(
            out,
            "#[allow(unreachable_patterns)]\nfn __status_{0}(e: &IrqError) -> u16 {{\n    let v = match e.kind {{ {1}, _ => return 500 }};\n    match __irqm_{0}::__irq_status(v) {{ Ok(code) if (400..=599).contains(&code) => code as u16, _ => 500 }}\n}}\n",
            feature.name,
            arms.join(", ")
        )
        .unwrap();
    }
    for (index, route) in app.routes.iter().enumerate() {
        emit_handler(index, route, &mut out);
    }
    // The route table: method, URL pattern, handler.
    out.push_str("fn __route(method: &str, segs: &[String], query: &[(String, String)], body: &str, media: &str, bearer: Option<&str>) -> __RtResponse {\n    let mut allowed: Vec<&str> = Vec::new();\n");
    for (index, route) in app.routes.iter().enumerate() {
        let pattern: Vec<String> = route
            .segments
            .iter()
            .map(|s| match s {
                Ok(lit) => format!("Some(\"{lit}\")"),
                Err(_) => "None".into(),
            })
            .collect();
        let call = match route.cache {
            Some(seconds) => {
                let language = if route.takes_lang() {
                    "Some(&__rt_language(query, __LANGUAGES))"
                } else {
                    "None"
                };
                format!(
                    "__rt_cached({seconds}, {language}.map(|l: &String| l.as_str()), segs, query, || __handle_{index}(&params, query, body, media, bearer))"
                )
            }
            None => format!("__handle_{index}(&params, query, body, media, bearer)"),
        };
        writeln!(
            out,
            "    if let Some(params) = __rt_match(segs, &[{}]) {{ if method == \"{}\" {{ __rt_matched({:?}); return {call}; }} allowed.push(\"{}\"); }}",
            pattern.join(", "),
            route.method.to_uppercase(),
            route.path,
            route.method.to_uppercase()
        )
        .unwrap();
    }
    out.push_str("    if allowed.is_empty() { __RtResponse::error(404, \"NotFound\", None) } else { let mut r = __RtResponse::error(405, \"MethodNotAllowed\", None); r.allow = Some(allowed.join(\", \")); r }\n}\n\n");
    writeln!(out, "const __DEFAULT_PORT: u16 = {};", app.port).unwrap();
    // `[i18n] languages`, the default first.
    writeln!(
        out,
        "#[allow(dead_code)]\nconst __LANGUAGES: &[&str] = &[{}];",
        app.languages
            .iter()
            .map(|l| format!("{l:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    )
    .unwrap();
    // The files of static/ go inside the binary: the server needs nothing beside it.
    let mut embedded = Vec::new();
    for file in &app.statics {
        let path = app.root.join(&file.file);
        let path = path.canonicalize().unwrap_or(path);
        let path = path
            .to_str()
            .ok_or_else(|| format!("{}: the path is not UTF-8", file.file.display()))?;
        embedded.push(format!(
            "({:?}.to_string(), {:?}, include_bytes!({:?}).to_vec())",
            file.url, file.content_type, path
        ));
    }
    let statics = embedded.join(", ");
    // Mail: who sends and where messages wait (see http_runtime.rs).
    let mail = match (&app.mail.from, crate::needs_mail(modules)) {
        (Some(from), true) => format!("__rt_set_mail({from:?}, {:?});", app.mail.outbox),
        _ => String::new(),
    };
    // Only an app that takes files gets an uploads folder.
    let uploads = if irq_codegen_rust::needs_uploads(modules) {
        format!(
            "__rt_set_uploads({:?}, {}, vec![{}]);",
            app.uploads.dir,
            app.uploads.max_bytes,
            app.uploads
                .types
                .iter()
                .map(|t| format!("{t:?}.to_string()"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    } else {
        String::new()
    };
    writeln!(
        out,
        "fn __rt_settings() {{ __rt_configure(__RtConfig {{ max_body: {}, timeout_ms: {}, max_connections: {}, cors: vec![{}], public_writes_per_minute: {}, behind_proxy: {}, wasm: {} }}); __rt_set_static(vec![{}]); {} {} }}",
        app.web.max_body_bytes,
        app.web.timeout_ms,
        app.web.max_connections,
        app.web
            .cors
            .iter()
            .map(|o| format!("{o:?}.to_string()"))
            .collect::<Vec<_>>()
            .join(", "),
        app.web.public_writes_per_minute,
        app.web.behind_proxy,
        app.web.wasm,
        statics,
        uploads,
        mail
    )
    .unwrap();
    writeln!(
        out,
        "const __SECRETS: &[&str] = &[{}];\n/// Names only: a secret's value is never printed.\nfn __rt_check_secrets() {{ for name in __SECRETS {{ if std::env::var(name).is_err() {{ eprintln!(\"{{{{\\\"level\\\":\\\"warn\\\",\\\"secret_missing\\\":{{:?}}}}}}\", name); }} }} }}",
        app.secrets
            .iter()
            .map(|n| format!("{n:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    )
    .unwrap();
    // Jobs: one function each, the same steps as `dev::run_job`.
    let mut jobs = Vec::new();
    for (i, job) in app.jobs.iter().enumerate() {
        let function = crate::job_function(app, job).ok_or_else(|| {
            format!(
                "[jobs.{}]: no function {}.{}",
                job.name, job.feature, job.function
            )
        })?;
        let args: Vec<String> = function
            .parameters
            .iter()
            .map(|p| format!("Irq{}", p.ty))
            .collect();
        let uses_db = function.parameters.iter().any(|p| p.ty == "Db");
        let ok = if function.errors.is_empty() {
            "Ok(_)"
        } else {
            "Ok(Ok(_))"
        };
        let outcome = if function.errors.is_empty() {
            "match __result { Ok(_) => Ok(()), Err(t) => Err(format!(\"{:?}\", t)) }"
        } else {
            "match __result { Ok(Ok(_)) => Ok(()), Ok(Err(e)) => Err(match &e.message { Some(m) => format!(\"{:?}: {}\", e, m), None => format!(\"{:?}\", e) }), Err(t) => Err(format!(\"{:?}\", t)) }"
        };
        writeln!(
            out,
            "fn __job_{i}() -> Result<(), String> {{\n    __rt_request_finish(false);\n    {}let __result = {}({});\n    let __ok = matches!(__result, {ok});\n    {}__rt_request_finish(__ok);\n    {outcome}\n}}",
            if uses_db { "if let Err(e) = __rt_db_begin(true) { return Err(format!(\"database: {}\", e)); }\n    " } else { "" },
            function_path(&job.feature, &job.function),
            args.join(", "),
            if uses_db { "if !__rt_db_end(__ok) { __rt_request_finish(false); return Err(\"database: the commit failed\".to_string()); }\n    " } else { "" },
        )
        .unwrap();
        jobs.push(format!(
            "({:?}, {}, __job_{i} as fn() -> Result<(), String>)",
            job.name, job.every_seconds
        ));
    }
    writeln!(
        out,
        "fn __rt_jobs() {{ __rt_jobs_start(vec![{}]); }}",
        jobs.join(", ")
    )
    .unwrap();
    // The SMTP sender, when irq.toml says how mail leaves.
    let sender = match (&app.mail.smtp, &app.mail.from, crate::needs_mail(modules)) {
        (Some(smtp), Some(from), true) => format!(
            "if let Some(outbox) = __rt_mail_outbox() {{ __rt_mail_start_sender({smtp:?}, {:?}, {:?}, {from:?}, &outbox.to_string_lossy()); }}",
            app.mail.user_secret, app.mail.password_secret
        ),
        _ => String::new(),
    };
    writeln!(out, "fn __rt_mail() {{ {sender} }}").unwrap();
    if database {
        let migrations: Vec<String> = app
            .migrations
            .iter()
            .map(|m| format!("({:?}, {:?})", m.name, m.sql))
            .collect();
        writeln!(
            out,
            "const __DEFAULT_DB: &str = {:?};\nconst __PG_URL_SECRET: Option<&str> = {:?};\nconst __MIGRATIONS: &[(&str, &str)] = &[{}];\nconst __HTTP_ALLOW: &[&str] = &[{}];\nconst __HTTP_LIMITS: (u64, u64) = ({}, {});",
            app.database,
            app.postgres,
            migrations.join(", "),
            app.http
                .iter()
                .map(|h| format!("{h:?}"))
                .collect::<Vec<_>>()
                .join(", "),
            app.web.http_timeout_seconds,
            app.web.http_max_reply_bytes
        )
        .unwrap();
        out.push_str(DB_MAIN);
    } else {
        out.push_str(MAIN);
    }
    Ok(out)
}

/// The HTTP server, shared with `irq web dev` (see the file's header).
const HTTP_RUNTIME: &str = include_str!("http_runtime.rs");

/// SQLite and the database half of the runtime, shared with `irq web dev`.
const DB_RUNTIME: &str = include_str!("db_runtime.rs");

/// `main` of an app with a database: migrations first, then serve.
const DB_MAIN: &str = r#"
fn main() {
    __rt_check_secrets();
    __rt_settings();
    let (host, port, db) = __rt_args(__DEFAULT_PORT, __PG_URL_SECRET.is_none());
    // PostgreSQL: the URL comes from the environment and is never printed.
    let (db, shown) = match __PG_URL_SECRET {
        Some(secret) => match std::env::var(secret) {
            Ok(url) => {
                __rt_db_set_postgres(&url);
                (url, "PostgreSQL".to_string())
            }
            Err(_) => {
                eprintln!("set {} to the PostgreSQL URL", secret);
                std::process::exit(1);
            }
        },
        None => {
            let db = db.unwrap_or_else(|| __DEFAULT_DB.to_string());
            if let Some(dir) = std::path::Path::new(&db).parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            __rt_db_set_path(&db);
            (db.clone(), db)
        }
    };
    match __rt_db_migrate(&db, __MIGRATIONS) {
        Ok(n) => {
            let mut line = String::from("{\"level\":\"info\",\"database\":");
            __rt_http_str(&shown, &mut line);
            eprintln!("{},\"migrations_applied\":{}}}", line, n);
        }
        Err(e) => {
            eprintln!("database {}: {}", shown, e);
            std::process::exit(1);
        }
    }
    __rt_http_set_allow(&__HTTP_ALLOW.iter().map(|h| h.to_string()).collect::<Vec<_>>());
    __rt_http_set_limits(__HTTP_LIMITS.0, __HTTP_LIMITS.1);
    __rt_mail();
    __rt_jobs();
    let router: std::sync::Arc<__RtRouter> = std::sync::Arc::new(__route);
    __rt_listen(&host, port, router);
}
"#;

const MAIN: &str = "
fn main() {
    __rt_check_secrets();
    __rt_settings();
    __rt_jobs();
    let router: std::sync::Arc<__RtRouter> = std::sync::Arc::new(__route);
    __rt_main(__DEFAULT_PORT, router);
}
";
