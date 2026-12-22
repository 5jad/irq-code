//! `irq web audit`: what a person should review, as a short list.
//!
//! Most of the security rules in docs/framework/07-security.md hold by
//! construction: SQL is literal, `auth:` is mandatory, a user cannot be
//! forged. What the compiler cannot judge is listed here, with the file and
//! line to look at:
//!
//! - **public writes**: `auth: none` routes that change data (sign-up is one;
//!   are the others meant to be public?);
//! - **sessions from public routes**: login endpoints; each client may try
//!   `public_writes_per_minute` times a minute, and behind a proxy the limit
//!   needs `behind_proxy = true`;
//! - **`trusted_html`**: every use (HTML sent without escaping);
//! - **network**: routes that call other services (and which hosts);
//! - **secrets**: routes that read one (the value must not reach a response);
//! - **unconditional writes**: `UPDATE`/`DELETE` without `WHERE`;
//! - **settings**: limits raised above the defaults, CORS origins, and
//!   `wasm = true` (pages may compile WebAssembly);
//! - **rows chosen by the URL alone**: a route with `[id]` whose SQL selects
//!   or changes a row with one condition only. With a signed-in user that is
//!   the classic "edit another user's record" bug (IDOR). It is a heuristic: a
//!   second condition does not prove it is the owner.

use crate::database::{calls as sql_calls, line_of};
use crate::map::{calls, list, s};
use crate::{Input, WebApp};
use irq_hir::{ExpressionKind, Module};
use std::path::{Path, PathBuf};

/// One thing to review.
#[derive(Debug, Clone)]
pub struct Finding {
    /// `high` (very likely a bug) or `review` (needs a person's judgement).
    pub level: &'static str,
    pub kind: &'static str,
    /// `GET /tasks/:id`, when the finding is about a route.
    pub route: Option<String>,
    pub file: PathBuf,
    pub line: Option<usize>,
    pub message: String,
}

/// The audit: a summary of who may call what, then the findings.
pub struct Audit {
    pub routes: usize,
    pub public: usize,
    pub user: usize,
    pub role: usize,
    pub findings: Vec<Finding>,
}

/// The function `qualified` (`feature.name`) and the file it is written in.
fn function<'m>(
    app: &WebApp,
    modules: &'m [Module],
    qualified: &str,
) -> Option<(&'m irq_hir::Function, PathBuf)> {
    let (feature, name) = qualified.split_once('.')?;
    let index = app.features.iter().position(|f| f.name == feature)?;
    let f = modules[index].functions.iter().find(|f| f.name == name)?;
    let file = app.features[index]
        .origins
        .get(name)
        .cloned()
        .unwrap_or_else(|| Path::new("app").join(feature));
    Some((f, file))
}

/// The SQL keyword a statement starts with, upper case.
fn verb(sql: &str) -> String {
    sql.split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase()
}

/// The text after the top-level `WHERE`, upper case; `None` without one.
fn where_clause(sql: &str) -> Option<String> {
    let upper = sql.to_ascii_uppercase();
    let at = upper.find(" WHERE ")?;
    Some(upper[at + 7..].to_owned())
}

/// Whether a `WHERE` clause has more than one condition.
fn several_conditions(clause: &str) -> bool {
    let end = [" ORDER BY ", " LIMIT ", " RETURNING ", " GROUP BY "]
        .iter()
        .filter_map(|k| clause.find(k))
        .min()
        .unwrap_or(clause.len());
    clause[..end].contains(" AND ")
}

pub fn audit(app: &WebApp, modules: &[Module]) -> Audit {
    let mut findings = Vec::new();
    // `trusted_html` is the only way to unescaped HTML: every use is listed.
    for (index, feature) in app.features.iter().enumerate() {
        for f in &modules[index].functions {
            let file = feature
                .origins
                .get(&f.name)
                .cloned()
                .unwrap_or_else(|| Path::new("app").join(&feature.name));
            let mut uses = 0;
            irq_hir::visit_expressions(f, &mut |e| {
                if matches!(&e.kind, ExpressionKind::Intrinsic { name, .. } if name == "trusted_html")
                {
                    uses += 1;
                }
            });
            if uses > 0 {
                let line = app.features[index]
                    .module
                    .functions
                    .iter()
                    .find(|x| x.name == f.name)
                    .map(|x| x.line);
                findings.push(Finding {
                    level: "review",
                    kind: "trusted_html",
                    route: None,
                    file: file.clone(),
                    line,
                    message: format!(
                        "`{}` uses `trusted_html` {uses} time(s): that text is sent as HTML without escaping; it must never contain anything a user wrote",
                        crate::unmangle(&f.name)
                    ),
                });
            }
        }
    }
    // Unconditional writes anywhere in the app.
    for (index, feature) in app.features.iter().enumerate() {
        for f in &modules[index].functions {
            let file = feature
                .origins
                .get(&f.name)
                .cloned()
                .unwrap_or_else(|| Path::new("app").join(&feature.name));
            for call in sql_calls(f) {
                let v = verb(call.sql);
                if (v == "UPDATE" || v == "DELETE") && where_clause(call.sql).is_none() {
                    findings.push(Finding {
                        level: "high",
                        kind: "write_without_where",
                        route: None,
                        line: line_of(&app.root, &file, call.sql),
                        file: file.clone(),
                        message: format!(
                            "`{v}` without `WHERE` changes every row of the table: {}",
                            call.sql
                        ),
                    });
                }
            }
        }
    }
    let (mut public, mut user, mut role) = (0, 0, 0);
    for route in &app.routes {
        match route.auth.as_str() {
            "none" => public += 1,
            "user" => user += 1,
            _ => role += 1,
        }
        let label = format!("{} {}", route.method.to_uppercase(), route.path);
        let index = app
            .features
            .iter()
            .position(|f| f.name == route.feature)
            .expect("loaded feature");
        let mut reached = vec![format!("{}.{}", route.feature, route.function)];
        reached.extend(calls(modules, index, &route.function));
        let mut starts_session = false;
        let mut sends_mail = false;
        let mut reads_secret: Vec<String> = Vec::new();
        let mut calls_out: Vec<String> = Vec::new();
        let mut runs_code = false;
        let mut statements = Vec::new();
        for qualified in &reached {
            let Some((f, file)) = function(app, modules, qualified) else {
                continue;
            };
            irq_hir::visit_expressions(f, &mut |e| {
                if let ExpressionKind::Intrinsic { name, args, .. } = &e.kind {
                    if name == "start_session" {
                        starts_session = true;
                    }
                    if name == "send_mail" {
                        sends_mail = true;
                    }
                    if name.starts_with("sandbox_") {
                        runs_code = true;
                    }
                    if matches!(
                        name.as_str(),
                        "http_get"
                            | "http_post"
                            | "http_get_with"
                            | "http_post_with"
                            | "http_post_stream"
                    ) {
                        let host = match crate::literal_authority(&args[1]) {
                            Some(Ok(host)) => host,
                            _ => "a host chosen at run time (still only from [http] allow)".into(),
                        };
                        if !calls_out.contains(&host) {
                            calls_out.push(host);
                        }
                    }
                    if name == "read_secret"
                        && let ExpressionKind::String(secret) = &args[1].kind
                        && !reads_secret.contains(secret)
                    {
                        reads_secret.push(secret.clone());
                    }
                }
            });
            for call in sql_calls(f) {
                statements.push((call.op.to_owned(), call.sql.to_owned(), file.clone()));
            }
        }
        let public_route = route.auth == "none";
        let takes_files = route.inputs.iter().any(
            |(_, input)| matches!(input, crate::Input::Payload(fields) if crate::dev::takes_files(fields)),
        );
        if takes_files {
            findings.push(Finding {
                level: if public_route { "review" } else { "info" },
                kind: "accepts_files",
                route: Some(label.clone()),
                file: route.file.clone(),
                line: Some(route.line),
                message: format!(
                    "{} files of the types [uploads] allows ({}), up to {} bytes a request: who may fill the disk, and does anything delete them?",
                    if public_route { "anyone may send" } else { "signed-in users send" },
                    app.uploads.types.join(", "),
                    app.uploads.max_bytes
                ),
            });
        }
        if sends_mail {
            findings.push(Finding {
                level: if public_route { "review" } else { "info" },
                kind: "sends_mail",
                route: Some(label.clone()),
                file: route.file.clone(),
                line: Some(route.line),
                message: if public_route {
                    format!("anyone may call it and it sends mail: check who receives it, or it can be used to send mail to strangers (each client may call it {} times a minute)", app.web.public_writes_per_minute)
                } else {
                    "it sends mail: check who receives it and what the text holds".into()
                },
            });
        }
        if public_route && route.writes_db {
            findings.push(Finding {
                level: "review",
                kind: if starts_session {
                    "public_session"
                } else {
                    "public_write"
                },
                route: Some(label.clone()),
                file: route.file.clone(),
                line: Some(route.line),
                message: if starts_session {
                    format!(
                        "anyone may call it and it starts sessions (a login): each client may try {} times a minute (`public_writes_per_minute`){}",
                        app.web.public_writes_per_minute,
                        if app.web.behind_proxy {
                            ""
                        } else {
                            "; behind a reverse proxy, set `behind_proxy = true` or every visitor counts as the proxy"
                        }
                    )
                } else {
                    "anyone may call it (`auth: none`) and it changes data: is that meant to be public?".into()
                },
            });
        }
        if !calls_out.is_empty() {
            findings.push(Finding {
                level: "review",
                kind: "calls_network",
                route: Some(label.clone()),
                file: route.file.clone(),
                line: Some(route.line),
                message: format!(
                    "calls {}: check what it sends there, and that a slow reply cannot hold the request (the timeout is {} s)",
                    calls_out.join(", "),
                    app.web.http_timeout_seconds
                ),
            });
        }
        if runs_code {
            findings.push(Finding {
                level: "review",
                kind: "runs_code",
                route: Some(label.clone()),
                file: route.file.clone(),
                line: Some(route.line),
                message: "runs IRQ source it is given in a sandboxed process (no environment, no files, no network, capped time and memory); check who may call it and how often".into(),
            });
        }
        if !reads_secret.is_empty() {
            findings.push(Finding {
                level: "review",
                kind: "reads_secret",
                route: Some(label.clone()),
                file: route.file.clone(),
                line: Some(route.line),
                message: format!(
                    "reads {}: make sure the value goes only where it is meant to (never into a response or a log)",
                    reads_secret.join(", ")
                ),
            });
        }
        let by_url = route
            .inputs
            .iter()
            .any(|(_, i)| matches!(i, Input::Path(fields) if !fields.is_empty()));
        if !by_url {
            continue;
        }
        for (op, sql, file) in &statements {
            let v = verb(sql);
            let Some(clause) = where_clause(sql) else {
                continue;
            };
            if several_conditions(&clause) || !(v == "SELECT" || v == "UPDATE" || v == "DELETE") {
                continue;
            }
            let writes = v != "SELECT";
            if !writes && public_route {
                continue; // reading a public record by its id is the usual case
            }
            findings.push(Finding {
                level: "review",
                kind: "row_chosen_by_url",
                route: Some(label.clone()),
                line: line_of(&app.root, file, sql),
                file: file.clone(),
                message: format!(
                    "`{op}` {} the row the URL names with one condition only; if rows belong to users, add the owner (`AND owner = ?`) so one user cannot reach another's: {sql}",
                    if writes { "changes" } else { "reads" }
                ),
            });
        }
    }
    // Settings above the safe defaults, and browsers allowed in.
    let defaults = crate::WebSettings::default();
    let manifest = PathBuf::from("irq.toml");
    for (key, value, default) in [
        (
            "max_body_bytes",
            app.web.max_body_bytes as u64,
            defaults.max_body_bytes as u64,
        ),
        ("timeout_ms", app.web.timeout_ms, defaults.timeout_ms),
        (
            "max_connections",
            app.web.max_connections as u64,
            defaults.max_connections as u64,
        ),
        (
            "public_writes_per_minute",
            app.web.public_writes_per_minute as u64,
            defaults.public_writes_per_minute as u64,
        ),
        (
            "[http] timeout_seconds",
            app.web.http_timeout_seconds,
            defaults.http_timeout_seconds,
        ),
        (
            "[http] max_reply_kib",
            app.web.http_max_reply_bytes / 1024,
            defaults.http_max_reply_bytes / 1024,
        ),
    ] {
        if value > default {
            findings.push(Finding {
                level: "review",
                kind: "raised_limit",
                route: None,
                file: manifest.clone(),
                line: None,
                message: format!(
                    "`{key} = {value}` is above the default {default}: larger limits make a slow or huge request cheaper to send"
                ),
            });
        }
    }
    if app.web.wasm {
        findings.push(Finding {
            level: "review",
            kind: "wasm_pages",
            route: None,
            file: manifest.clone(),
            line: None,
            message: "`wasm = true`: pages may compile WebAssembly (`'wasm-unsafe-eval'`); only modules from static/ can load, so review what static/ holds".into(),
        });
    }
    if !app.web.cors.is_empty() {
        findings.push(Finding {
            level: "review",
            kind: "cors_origins",
            route: None,
            file: manifest,
            line: None,
            message: format!(
                "browsers on {} may call this API with the user's token; are they all yours?",
                app.web.cors.join(", ")
            ),
        });
    }
    findings.sort_by_key(|f| (f.level != "high", f.file.clone(), f.line));
    Audit {
        routes: app.routes.len(),
        public,
        user,
        role,
        findings,
    }
}

pub fn audit_json(app: &WebApp, a: &Audit) -> String {
    let rows: Vec<String> = a
        .findings
        .iter()
        .map(|f| {
            format!(
                "{{\"level\":{},\"kind\":{},\"route\":{},\"file\":{},\"line\":{},\"message\":{}}}",
                s(f.level),
                s(f.kind),
                f.route.as_deref().map_or("null".into(), s),
                s(&f.file.to_string_lossy().replace('\\', "/")),
                f.line.map_or("null".into(), |l| l.to_string()),
                s(&f.message)
            )
        })
        .collect();
    format!(
        "{{\"status\":\"ok\",\"kind\":\"web_audit\",\"app\":{},\"routes\":{{\"total\":{},\"public\":{},\"user\":{},\"role\":{}}},\"high\":{},\"review\":{},\"findings\":{}}}",
        s(&app.name),
        a.routes,
        a.public,
        a.user,
        a.role,
        a.findings.iter().filter(|f| f.level == "high").count(),
        a.findings.iter().filter(|f| f.level == "review").count(),
        list(rows)
    )
}

pub fn audit_markdown(app: &WebApp, a: &Audit) -> String {
    let mut out = format!(
        "# Security review: {}\n\n{} routes: {} public (`auth: none`), {} for signed-in users, {} for a role.\n\n",
        app.name, a.routes, a.public, a.user, a.role
    );
    if a.findings.is_empty() {
        out.push_str("Nothing to review.\n");
        return out;
    }
    out.push_str("| Level | What | Where | Why |\n| --- | --- | --- | --- |\n");
    for f in &a.findings {
        let place = match f.line {
            Some(line) => format!("{}:{line}", f.file.display()),
            None => f.file.display().to_string(),
        };
        out.push_str(&format!(
            "| {} | {} | `{}`{} | {} |\n",
            f.level,
            f.kind.replace('_', " "),
            place.replace('\\', "/"),
            f.route
                .as_deref()
                .map(|r| format!(" ({r})"))
                .unwrap_or_default(),
            f.message.replace('|', "\\|")
        ));
    }
    out
}
