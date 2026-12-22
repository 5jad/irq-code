//! `irq web dev`: serves the app with the reference interpreter, without `rustc`.
//!
//! The HTTP layer is the same code the built server uses
//! (`http_runtime.rs`), and the request-to-call steps below mirror the
//! handlers that `server.rs` generates, in the same order with the same
//! responses. `tests/web.rs` sends the same requests to both servers and
//! compares the answers.
//!
//! Before each request the app's files are fingerprinted. When anything
//! changed, the app is loaded and checked again. If it has errors, they are
//! reported once and every request gets `500 {"error":"AppHasErrors"}` until
//! they are fixed.

use crate::db_runtime::{
    __RtDbOut, __rt_authorize, __rt_db_begin, __rt_db_end, __rt_db_migrate, __rt_db_run,
    __rt_db_set_path, __rt_end_session, __rt_hash_password, __rt_start_session,
    __rt_verify_password, IrqDbValue,
};
use crate::http_runtime::{__RtResponse, __RtRouter, __rt_listen, __rt_match, __rt_trap};
use crate::{Input, Route, WebApp, WebDiagnostic};
use irq_hir::{Module, Type};
use irq_interp::{Outcome, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Interpreter steps one request may take before it traps.
const STEP_BUDGET: u64 = 50_000_000;

pub(crate) struct Loaded {
    pub(crate) app: WebApp,
    pub(crate) modules: Vec<Module>,
}

struct State {
    fingerprint: u64,
    loaded: Result<Arc<Loaded>, ()>,
}

/// A cheap fingerprint of `irq.toml` and everything under `app/`: paths,
/// sizes and modification times.
fn fingerprint(root: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    fn walk(dir: &Path, out: &mut Vec<(PathBuf, u64, Option<std::time::SystemTime>)>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                walk(&path, out);
            } else {
                out.push((path, meta.len(), meta.modified().ok()));
            }
        }
    }
    let mut files = Vec::new();
    walk(&root.join("app"), &mut files);
    walk(&root.join("static"), &mut files);
    walk(&root.join("db"), &mut files);
    if let Ok(meta) = std::fs::metadata(root.join("irq.toml")) {
        files.push((root.join("irq.toml"), meta.len(), meta.modified().ok()));
    }
    files.sort();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    files.hash(&mut hasher);
    hasher.finish()
}

/// The uploads folder: `--uploads DIR`, or `[uploads] dir` inside the app.
pub(crate) static UPLOADS_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// The outbox: `irq web test`'s own folder, or `[mail] outbox` inside the app.
pub(crate) static OUTBOX_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

fn load(root: &Path, db: Option<&Path>) -> Result<Loaded, Vec<WebDiagnostic>> {
    let app = crate::load(root)?;
    let modules = crate::lower(&app).map_err(|m| vec![WebDiagnostic::web(None, None, m)])?;
    let loaded = Loaded { app, modules };
    let target = match (db, &loaded.app.postgres) {
        (Some(path), None) => DbTarget::File(path.to_owned()),
        (Some(_), Some(secret)) => {
            return Err(vec![WebDiagnostic::web(
                Some(PathBuf::from("irq.toml")),
                None,
                format!("`--db` names a SQLite file; this app uses PostgreSQL from {secret}"),
            )]);
        }
        (None, _) => database_target(&loaded.app, root)?,
    };
    open_database(&loaded, &target)?;
    Ok(loaded)
}

/// Where the app's data lives.
pub(crate) enum DbTarget {
    File(PathBuf),
    /// A PostgreSQL URL (it may hold a password: never print it).
    Postgres(String),
}

/// The app's database: its SQLite file, or the PostgreSQL URL from the
/// environment variable `url_secret` names.
pub(crate) fn database_target(app: &WebApp, root: &Path) -> Result<DbTarget, Vec<WebDiagnostic>> {
    match &app.postgres {
        None => Ok(DbTarget::File(root.join(&app.database))),
        Some(secret) => std::env::var(secret).map(DbTarget::Postgres).map_err(|_| {
            vec![WebDiagnostic::web(
                Some(PathBuf::from("irq.toml")),
                None,
                format!(
                    "set {secret} to the PostgreSQL URL (postgres://user:password@host/database)"
                ),
            )]
        }),
    }
}

/// Points requests at `path` and applies the migrations not applied yet.
pub(crate) fn open_database(loaded: &Loaded, target: &DbTarget) -> Result<(), Vec<WebDiagnostic>> {
    let web = &loaded.app.web;
    crate::http_runtime::__rt_configure(crate::http_runtime::__RtConfig {
        max_body: web.max_body_bytes,
        timeout_ms: web.timeout_ms,
        max_connections: web.max_connections,
        cors: web.cors.clone(),
        public_writes_per_minute: web.public_writes_per_minute,
        behind_proxy: web.behind_proxy,
        wasm: web.wasm,
    });
    crate::db_runtime::__rt_http_set_allow(&loaded.app.http);
    // `irq web dev` and `irq web test` run sandboxed code with this same program.
    if let Ok(exe) = std::env::current_exe() {
        crate::db_runtime::__rt_sandbox_set_binary(&exe.to_string_lossy());
    }
    crate::db_runtime::__rt_http_set_limits(web.http_timeout_seconds, web.http_max_reply_bytes);
    let files = crate::statics::read_all(&loaded.app)
        .map_err(|m| vec![WebDiagnostic::web(Some(PathBuf::from("static")), None, m)])?;
    crate::http_runtime::__rt_set_static(files);
    if crate::needs_mail(&loaded.modules)
        && let Some(from) = &loaded.app.mail.from
    {
        let outbox = OUTBOX_DIR
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_else(|| loaded.app.root.join(&loaded.app.mail.outbox));
        crate::http_runtime::__rt_set_mail(from, &outbox.to_string_lossy());
    }
    if irq_codegen_rust::needs_uploads(&loaded.modules) {
        let dir = UPLOADS_DIR
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .unwrap_or_else(|| loaded.app.root.join(&loaded.app.uploads.dir));
        crate::http_runtime::__rt_set_uploads(
            &dir.to_string_lossy(),
            loaded.app.uploads.max_bytes,
            loaded.app.uploads.types.clone(),
        );
    }
    if !crate::needs_native(&loaded.app, &loaded.modules) {
        return Ok(());
    }
    let (address, shown) = match target {
        DbTarget::File(path) => {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let path = path.to_string_lossy().into_owned();
            __rt_db_set_path(&path);
            (path.clone(), path)
        }
        DbTarget::Postgres(url) => {
            crate::db_runtime::__rt_db_set_postgres(url);
            (url.clone(), "PostgreSQL".to_owned())
        }
    };
    let migrations: Vec<(&str, &str)> = loaded
        .app
        .migrations
        .iter()
        .map(|m| (m.name.as_str(), m.sql.as_str()))
        .collect();
    __rt_db_migrate(&address, &migrations).map_err(|m| {
        vec![WebDiagnostic::web(
            Some(Path::new("db").join("migrations")),
            None,
            format!("{shown}: {m}"),
        )]
    })?;
    Ok(())
}

/// The interpreter's database: the request's SQLite connection, through the
/// same runtime the built server uses.
struct Sqlite;

/// The native host (SQLite, passwords, sessions) for running app code in the
/// interpreter, as `dev` does; `irq web test` uses it for `test` blocks.
pub fn host() -> impl irq_interp::DbHost {
    Sqlite
}

impl irq_interp::DbHost for Sqlite {
    fn run(
        &mut self,
        op: &str,
        sql: &str,
        params: &[irq_interp::DbValue],
    ) -> Result<irq_interp::DbOutput, String> {
        use irq_interp::{DbOutput, DbValue};
        let params: Vec<IrqDbValue> = params
            .iter()
            .map(|p| match p {
                DbValue::Null => IrqDbValue::Null,
                DbValue::Int(n) => IrqDbValue::Int(*n),
                DbValue::Real(bits) => IrqDbValue::Real(*bits),
                DbValue::Text(t) => IrqDbValue::Text(t.clone()),
            })
            .collect();
        let back = |v: IrqDbValue| match v {
            IrqDbValue::Null => DbValue::Null,
            IrqDbValue::Int(n) => DbValue::Int(n),
            IrqDbValue::Real(bits) => DbValue::Real(bits),
            IrqDbValue::Text(t) => DbValue::Text(t),
        };
        let result = __rt_db_run(op, sql, &params).map(|out| match out {
            __RtDbOut::Rows(columns, rows) => DbOutput::Rows {
                columns,
                rows: rows
                    .into_iter()
                    .map(|r| r.into_iter().map(back).collect())
                    .collect(),
            },
            __RtDbOut::Changed(n) => DbOutput::Changed(n),
            __RtDbOut::Inserted(id) => DbOutput::Inserted(id),
        });
        if let Err(e) = &result {
            log_db_error(e);
        }
        result
    }

    fn native(
        &mut self,
        op: &str,
        args: &[irq_interp::DbValue],
    ) -> Result<irq_interp::DbValue, String> {
        use irq_interp::DbValue;
        let text = |i: usize| match args.get(i) {
            Some(DbValue::Text(s)) => s.clone(),
            _ => String::new(),
        };
        let result = match op {
            "hash_password" => __rt_hash_password(&text(0)).map(DbValue::Text),
            "verify_password" => Ok(DbValue::Int(i64::from(__rt_verify_password(
                &text(0),
                &text(1),
            )))),
            "start_session" => {
                let id = match args.first() {
                    Some(DbValue::Int(n)) => *n,
                    _ => 0,
                };
                let roles: Vec<String> = text(1)
                    .split(',')
                    .filter(|r| !r.is_empty())
                    .map(str::to_owned)
                    .collect();
                __rt_start_session(id, &roles).map(DbValue::Text)
            }
            "end_session" => __rt_end_session(&text(0)).map(|()| DbValue::Null),
            "issue_token" => {
                let number = |i: usize| match args.get(i) {
                    Some(DbValue::Int(n)) => *n,
                    _ => 0,
                };
                crate::db_runtime::__rt_issue_token(
                    &text(0),
                    number(1),
                    u64::try_from(number(2)).unwrap_or(0),
                )
                .map(DbValue::Text)
            }
            // Not a failure to log: a bad token is the route's `InvalidToken`.
            "redeem_token" => {
                return crate::db_runtime::__rt_redeem_token(&text(0), &text(1)).map(DbValue::Int);
            }
            "http_get" => {
                crate::db_runtime::__rt_http("GET", &text(0), None, "").map(DbValue::Text)
            }
            "http_post" => crate::db_runtime::__rt_http("POST", &text(0), Some(&text(1)), "")
                .map(DbValue::Text),
            "http_get_with" => {
                crate::db_runtime::__rt_http("GET", &text(0), None, &text(1)).map(DbValue::Text)
            }
            "http_post_with" => {
                crate::db_runtime::__rt_http("POST", &text(0), Some(&text(1)), &text(2))
                    .map(DbValue::Text)
            }
            "sandbox_check" => Ok(DbValue::Text(crate::db_runtime::__rt_sandbox(
                "check",
                &text(0),
                "",
                &[],
            ))),
            "sandbox_verify" => Ok(DbValue::Text(crate::db_runtime::__rt_sandbox(
                "verify",
                &text(0),
                "",
                &[],
            ))),
            "sandbox_run" => {
                let packed = text(2);
                let mut parts = packed.split('\0');
                let count: usize = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
                let args: Vec<String> = parts.take(count).map(str::to_owned).collect();
                Ok(DbValue::Text(crate::db_runtime::__rt_sandbox(
                    "run",
                    &text(0),
                    &text(1),
                    &args,
                )))
            }
            "http_post_stream" => {
                let paths = text(4);
                let paths: Vec<&str> = paths.split('\n').filter(|p| !p.is_empty()).collect();
                let topic = text(3);
                crate::db_runtime::__rt_http_stream(
                    &text(0),
                    &text(1),
                    &text(2),
                    &paths,
                    &|chunk| crate::http_runtime::__rt_publish_now(&topic, chunk),
                )
                .map(DbValue::Text)
            }
            "upload_name" => Ok(DbValue::Text(crate::http_runtime::__rt_upload_name(&text(
                0,
            )))),
            "upload_type" => Ok(DbValue::Text(crate::http_runtime::__rt_upload_type(&text(
                0,
            )))),
            "upload_size" => Ok(DbValue::Int(
                i64::try_from(crate::http_runtime::__rt_upload_size(&text(0))).unwrap_or(i64::MAX),
            )),
            "save_upload" => Ok(DbValue::Text(crate::http_runtime::__rt_upload_save(&text(
                0,
            )))),
            // A refused message is the route's `InvalidMail`, not a failure to log.
            "send_mail" => {
                return if crate::http_runtime::__rt_mail_send(&text(0), &text(1), &text(2)) {
                    Ok(DbValue::Null)
                } else {
                    Err("InvalidMail".into())
                };
            }
            "publish" => {
                crate::http_runtime::__rt_publish(&text(0), &text(1));
                return Ok(DbValue::Null);
            }
            "listen" => return Ok(DbValue::Text(text(0))),
            "thumbnail" => {
                let width = match args.get(1) {
                    Some(DbValue::Int(n)) => u32::try_from(*n).unwrap_or(u32::MAX),
                    _ => 0,
                };
                return crate::http_runtime::__rt_upload_thumbnail(
                    &text(0),
                    width,
                    crate::db_runtime::__rt_image_resize,
                )
                .map(DbValue::Text)
                .map_err(str::to_owned);
            }
            // Not a failure to log: a missing file is the route's `NotFound`.
            "download" => {
                return if crate::http_runtime::__rt_upload_exists(&text(0)) {
                    Ok(DbValue::Text(text(0)))
                } else {
                    Err("NotFound".into())
                };
            }
            "delete_upload" => {
                return if crate::http_runtime::__rt_upload_delete(&text(0)) {
                    Ok(DbValue::Null)
                } else {
                    Err("NotFound".into())
                };
            }
            other => Err(format!("`{other}` is not a native built-in")),
        };
        if let Err(e) = &result {
            log_db_error(e);
        }
        result
    }
}

fn log_db_error(e: &str) {
    let mut line = String::from("{\"level\":\"warn\",\"db_error\":");
    crate::http_runtime::__rt_http_str(e, &mut line);
    line.push('}');
    eprintln!("{line}");
}

/// Serves `root` on `host:port` until the process ends, with its SQLite file at
/// `db` when given (as a built server's `--db`). `report` is called
/// with the diagnostics each time a reload finds errors, and with an empty
/// slice when the app loads cleanly. With `watch` false (`irq web serve`
/// without Rust) the app is loaded once and files are not watched.
pub fn serve(
    root: &Path,
    host: &str,
    port: Option<u16>,
    db: Option<PathBuf>,
    uploads: Option<PathBuf>,
    watch: bool,
    report: impl Fn(&[WebDiagnostic]) + Send + Sync + 'static,
) -> Result<(), Vec<WebDiagnostic>> {
    *UPLOADS_DIR.lock().unwrap_or_else(|e| e.into_inner()) = uploads;
    let first = load(root, db.as_deref())?;
    let first_smtp = first.app.mail.smtp.clone();
    for name in &first.app.secrets {
        if std::env::var(name).is_err() {
            eprintln!("{{\"level\":\"warn\",\"secret_missing\":{name:?}}}");
        }
    }
    let port = port.unwrap_or(first.app.port);
    report(&[]);
    let state = Mutex::new(State {
        fingerprint: fingerprint(root),
        loaded: Ok(Arc::new(first)),
    });
    let root = root.to_owned();
    // Reloads when a file changed; answers the app as it is now.
    let current = Arc::new(move || {
        let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
        if !watch {
            return state.loaded.clone();
        }
        let now = fingerprint(&root);
        if now != state.fingerprint {
            state.fingerprint = now;
            state.loaded = match load(&root, db.as_deref()) {
                Ok(loaded) => {
                    report(&[]);
                    Ok(Arc::new(loaded))
                }
                Err(problems) => {
                    report(&problems);
                    Err(())
                }
            };
        }
        state.loaded.clone()
    });
    let reload = current.clone();
    crate::http_runtime::__rt_set_static_hook(Arc::new(move || {
        let _ = reload();
    }));
    // Mail leaves by SMTP when irq.toml says how; otherwise it stays in the outbox.
    if let (Ok(loaded), Some(smtp)) = (current(), first_smtp) {
        if let (Some(from), Some(outbox)) = (
            &loaded.app.mail.from,
            crate::http_runtime::__rt_mail_outbox(),
        ) {
            crate::db_runtime::__rt_mail_start_sender(
                &smtp,
                loaded.app.mail.user_secret.as_deref(),
                loaded.app.mail.password_secret.as_deref(),
                from,
                &outbox.to_string_lossy(),
            );
        }
    }
    // Jobs: each runs `every` after its last run (the first, `every` after start).
    // The list follows reloads; one job runs at a time.
    let scheduler = current.clone();
    std::thread::spawn(move || {
        let mut due: std::collections::BTreeMap<String, std::time::Instant> =
            std::collections::BTreeMap::new();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let Ok(loaded) = scheduler() else { continue };
            let now = std::time::Instant::now();
            for job in &loaded.app.jobs {
                let every = std::time::Duration::from_secs(job.every_seconds);
                let next = *due.entry(job.name.clone()).or_insert(now + every);
                if now >= next {
                    let started = std::time::Instant::now();
                    let outcome = run_job(&loaded, &job.name);
                    job_log(&job.name, &outcome, started.elapsed().as_millis());
                    due.insert(job.name.clone(), std::time::Instant::now() + every);
                }
            }
        }
    });
    let router: Arc<__RtRouter> = Arc::new(move |method, segs, query, body, media, bearer| {
        let current = current();
        match current {
            Ok(loaded) => route(&loaded, method, segs, query, body, media, bearer).0,
            Err(()) => __RtResponse::error(500, "AppHasErrors", None),
        }
    });
    __rt_listen(host, port, router);
    Ok(())
}

/// Runs job `name` once, as the server's scheduler does: in one transaction
/// when it takes `db`, with files and mail kept only when it succeeds.
/// `Err` holds the error's name or the trap.
pub(crate) fn run_job(loaded: &Loaded, name: &str) -> Result<(), String> {
    let job = loaded
        .app
        .jobs
        .iter()
        .find(|j| j.name == name)
        .ok_or_else(|| format!("there is no [jobs.{name}] in irq.toml"))?;
    let index = loaded
        .app
        .features
        .iter()
        .position(|f| f.name == job.feature)
        .ok_or_else(|| format!("there is no feature `{}`", job.feature))?;
    let function = crate::job_function(&loaded.app, job)
        .ok_or_else(|| format!("there is no `{}.{}`", job.feature, job.function))?;
    let args: Vec<Value> = function
        .parameters
        .iter()
        .map(|p| Value::Cap(p.ty.clone()))
        .collect();
    let uses_db = function.parameters.iter().any(|p| p.ty == "Db");
    crate::http_runtime::__rt_request_done(false);
    if uses_db {
        __rt_db_begin(true).map_err(|e| format!("database: {e}"))?;
    }
    let outcome = irq_interp::call_with_db(
        &loaded.modules,
        index,
        &job.function,
        args,
        STEP_BUDGET,
        &mut Sqlite,
    );
    let ok = matches!(outcome, Outcome::Ok(_));
    if uses_db && !__rt_db_end(ok) {
        crate::http_runtime::__rt_request_done(false);
        return Err("database: the commit failed".into());
    }
    crate::http_runtime::__rt_request_done(ok);
    match outcome {
        Outcome::Ok(_) => Ok(()),
        Outcome::Err(failure) => Err(match failure.message {
            Some(message) => format!("{}: {message}", failure.tag),
            None => failure.tag,
        }),
        Outcome::Trap(trap) => Err(format!("{trap:?}")),
    }
}

/// `irq web job <app> <name>`: loads the app (its database, `db` when given)
/// and runs the job once. Its mail goes to the outbox, which a running server
/// sends.
pub fn run_job_once(
    root: &Path,
    name: &str,
    db: Option<PathBuf>,
) -> Result<Result<(), String>, Vec<WebDiagnostic>> {
    let loaded = load(root, db.as_deref())?;
    if !loaded.app.jobs.iter().any(|j| j.name == name) {
        return Err(vec![WebDiagnostic::web(
            Some(PathBuf::from("irq.toml")),
            None,
            format!("there is no [jobs.{name}]"),
        )]);
    }
    let started = std::time::Instant::now();
    let outcome = run_job(&loaded, name);
    job_log(name, &outcome, started.elapsed().as_millis());
    Ok(outcome)
}

/// One log line for a job's run (the same as the built server's).
pub(crate) fn job_log(name: &str, outcome: &Result<(), String>, ms: u128) {
    let mut line = String::from("{");
    if outcome.is_err() {
        line.push_str("\"level\":\"error\",");
    }
    line.push_str("\"job\":");
    crate::http_runtime::__rt_http_str(name, &mut line);
    match outcome {
        Ok(()) => line.push_str(",\"status\":\"ok\""),
        Err(why) => {
            line.push_str(",\"status\":\"failed\",\"why\":");
            crate::http_runtime::__rt_http_str(why, &mut line);
        }
    }
    line.push_str(&format!(",\"ms\":{ms}}}"));
    eprintln!("{line}");
}

/// The visitor's language among the app's (`__rt_language`).
fn language_of(loaded: &Loaded, query: &[(String, String)]) -> String {
    let languages: Vec<&str> = loaded.app.languages.iter().map(String::as_str).collect();
    crate::http_runtime::__rt_language(query, &languages)
}

/// The route table: the first route whose pattern matches answers; a URL that
/// matches only with other methods gets 405 with `Allow`. Also returns the
/// index of the route that answered.
pub(crate) fn route(
    loaded: &Loaded,
    method: &str,
    segs: &[String],
    query: &[(String, String)],
    body: &str,
    media: &str,
    bearer: Option<&str>,
) -> (__RtResponse, Option<usize>) {
    let mut allowed: Vec<String> = Vec::new();
    for (index, r) in loaded.app.routes.iter().enumerate() {
        let pattern: Vec<Option<&str>> = r
            .segments
            .iter()
            .map(|s| s.as_ref().ok().map(String::as_str))
            .collect();
        if let Some(params) = __rt_match(segs, &pattern) {
            let upper = r.method.to_uppercase();
            if method == upper {
                crate::http_runtime::__rt_matched(&r.path);
                let run = || handle(loaded, r, &params, query, body, media, bearer);
                let response = match r.cache {
                    Some(seconds) => {
                        let language = r.takes_lang().then(|| language_of(loaded, query));
                        crate::http_runtime::__rt_cached(
                            seconds,
                            language.as_deref(),
                            segs,
                            query,
                            run,
                        )
                    }
                    None => run(),
                };
                return (response, Some(index));
            }
            allowed.push(upper);
        }
    }
    let response = if allowed.is_empty() {
        __RtResponse::error(404, "NotFound", None)
    } else {
        let mut r = __RtResponse::error(405, "MethodNotAllowed", None);
        r.allow = Some(allowed.join(", "));
        r
    };
    (response, None)
}

/// Whether a `Payload` can come from an HTML form: every field a scalar or
/// `opt` of one (the same test as `server::form_fields`).
pub(crate) fn form_fields(fields: &[(String, String)], newtypes: &[&str]) -> bool {
    fields.iter().all(|(_, ty)| {
        let base = irq_ast::opt_element(ty).unwrap_or(ty);
        matches!(
            base,
            "str" | "bool" | "i32" | "i64" | "u32" | "u64" | "dec" | "f64" | "Upload"
        ) || newtypes.contains(&base)
    })
}

/// Whether a `Payload` takes files: it then comes only as `multipart/form-data`.
pub(crate) fn takes_files(fields: &[(String, String)]) -> bool {
    fields.iter().any(|(_, ty)| irq_ast::mentions_upload(ty))
}

/// A form body as a `Payload` value. The rules (the same in the built server):
/// unknown or repeated fields are 400 with the field; a missing field is 400,
/// except `opt` (`none`, as is an empty value) and `bool` (an unticked checkbox
/// sends nothing: `false`; `on` and `true` are `true`, `false` is `false`).
fn form_payload(
    fields: &[(String, String)],
    body: &str,
    scalar: &dyn Fn(&str, &str) -> Option<Value>,
) -> Result<Value, __RtResponse> {
    let Some(pairs) = crate::http_runtime::__rt_form(body) else {
        return Err(__RtResponse::error(400, "InvalidData", None));
    };
    for (k, _) in &pairs {
        if !fields.iter().any(|(n, _)| n == k) {
            return Err(__RtResponse::error(400, "InvalidData", Some(k)));
        }
    }
    let flag = |raw: &str| match raw {
        "on" | "true" => Some(Value::Bool(true)),
        "false" => Some(Value::Bool(false)),
        _ => None,
    };
    let mut values = Vec::new();
    for (field, ty) in fields {
        let bad = || __RtResponse::error(400, "InvalidData", Some(field));
        let mut found = pairs.iter().filter(|(k, _)| k == field);
        let first = found.next().map(|(_, v)| v.as_str());
        if found.next().is_some() {
            return Err(bad());
        }
        // A file field holds a handle the server made for this request.
        let file = |raw: &str| {
            crate::http_runtime::__rt_upload_known(raw)
                .then(|| Value::Str(raw.to_owned()))
                .ok_or_else(bad)
        };
        let value = match (irq_ast::opt_element(ty), first) {
            (Some(_), None | Some("")) => Value::Opt(None),
            (Some("Upload"), Some(raw)) => Value::Opt(Some(Box::new(file(raw)?))),
            (None, Some(raw)) if ty == "Upload" => file(raw)?,
            (Some("bool"), Some(raw)) => Value::Opt(Some(Box::new(flag(raw).ok_or_else(bad)?))),
            (Some(inner), Some(raw)) => {
                Value::Opt(Some(Box::new(scalar(raw, inner).ok_or_else(bad)?)))
            }
            (None, None) if ty == "bool" => Value::Bool(false),
            (None, None) => return Err(bad()),
            (None, Some(raw)) if ty == "bool" => flag(raw).ok_or_else(bad)?,
            (None, Some(raw)) => scalar(raw, ty).ok_or_else(bad)?,
        };
        values.push((field.clone(), value));
    }
    Ok(Value::Struct(values))
}

/// A path or query value of a scalar type, parsed exactly as the built server
/// parses it (Rust's `parse` for that integer type).
fn scalar(raw: &str, ty: &str) -> Option<Value> {
    Some(match ty {
        "str" => Value::Str(raw.to_owned()),
        "bool" => match raw {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => return None,
        },
        "i32" => Value::Int(raw.parse::<i32>().ok()?.into()),
        "i64" => Value::Int(raw.parse::<i64>().ok()?.into()),
        "u32" => Value::Int(raw.parse::<u32>().ok()?.into()),
        "u64" => Value::Int(raw.parse::<u64>().ok()?.into()),
        "dec" => Value::Dec(irq_interp::dec::__rt_dec_parse(raw)?),
        "f64" => Value::F64(irq_interp::float::__rt_f64_parse(raw)?.to_bits()),
        _ => return None,
    })
}

fn handle(
    loaded: &Loaded,
    route: &Route,
    params: &[String],
    query: &[(String, String)],
    body: &str,
    media: &str,
    bearer: Option<&str>,
) -> __RtResponse {
    let label = format!("{} {}", route.method.to_uppercase(), route.path);
    // No rate limit here: `dev` serves one developer and their tools, which
    // send many requests in a row. Built servers count public writes.
    // Who may call it comes first: an unauthorized client learns nothing more.
    let user = match __rt_authorize(&route.auth, bearer) {
        Ok(user) => user,
        Err(401) => return __RtResponse::error(401, "Unauthorized", None),
        Err(403) => return __RtResponse::error(403, "Forbidden", None),
        Err(_) => return __rt_trap("the session store failed", &label),
    };
    let index = loaded
        .app
        .features
        .iter()
        .position(|f| f.name == route.feature)
        .expect("a route belongs to a loaded feature");
    let prefix = route
        .function
        .rsplit_once('_')
        .map(|(p, _)| p.to_owned())
        .unwrap_or_default();
    let names: Vec<&str> = route
        .segments
        .iter()
        .filter_map(|s| s.as_ref().err().map(String::as_str))
        .collect();
    // A field of a newtype is read as its base, then built by its constructor.
    let read = |raw: &str, ty: &str| -> Option<Value> {
        let Some(n) = route.newtype(ty) else {
            return scalar(raw, ty);
        };
        let value = scalar(raw, &n.base)?;
        let owner = loaded.modules.iter().position(|m| m.name == n.feature)?;
        match irq_interp::call_in(&loaded.modules, owner, &n.name, vec![value], 1_000_000) {
            irq_interp::Outcome::Ok(v) => Some(v),
            _ => None,
        }
    };
    let mut args = Vec::new();
    for (_, input) in &route.inputs {
        match input {
            Input::Path(fields) => {
                let mut values = Vec::new();
                for (field, ty) in fields {
                    let at = names.iter().position(|p| p == field).unwrap_or(0);
                    let Some(value) = read(&params[at], ty) else {
                        return __RtResponse::error(404, "NotFound", None);
                    };
                    values.push((field.clone(), value));
                }
                args.push(Value::Struct(values));
            }
            Input::Query(fields) => {
                for (k, _) in query {
                    let known = fields.iter().any(|(n, _)| n == k);
                    let lang = k == "lang" && route.takes_lang();
                    if !(known || lang) {
                        return __RtResponse::error(400, "InvalidData", Some(k));
                    }
                }
                let mut values = Vec::new();
                for (field, ty) in fields {
                    let bad = || __RtResponse::error(400, "InvalidData", Some(field));
                    let mut found = query.iter().filter(|(k, _)| k == field);
                    let first = found.next();
                    if found.next().is_some() {
                        return bad();
                    }
                    let value = match (irq_ast::opt_element(ty), first) {
                        (Some(inner), Some((_, raw))) => match read(raw, inner) {
                            Some(v) => Value::Opt(Some(Box::new(v))),
                            None => return bad(),
                        },
                        (Some(_), None) => Value::Opt(None),
                        (None, Some((_, raw))) => match read(raw, ty) {
                            Some(v) => v,
                            None => return bad(),
                        },
                        (None, None) => return bad(),
                    };
                    values.push((field.clone(), value));
                }
                args.push(Value::Struct(values));
            }
            Input::Payload(fields) => {
                if takes_files(fields) && media != "multipart/form-data" {
                    return __RtResponse::error(415, "UnsupportedMediaType", None);
                }
                let form =
                    media == "application/x-www-form-urlencoded" || media == "multipart/form-data";
                if form && form_fields(fields, &route.newtype_names()) {
                    match form_payload(fields, body, &read) {
                        Ok(v) => args.push(v),
                        Err(response) => return response,
                    }
                    continue;
                }
                if media != "application/json" {
                    return __RtResponse::error(415, "UnsupportedMediaType", None);
                }
                let ty = Type::Struct(format!("{prefix}_Payload"), Vec::new());
                match irq_interp::decode_json_at(body, &ty, &loaded.modules, index) {
                    Ok(v) => args.push(v),
                    Err(at) => {
                        let field = (!at.is_empty()).then_some(at.as_str());
                        return __RtResponse::error(400, "InvalidData", field);
                    }
                }
            }
            Input::Capability(cap) if cap == "CurrentUser" => {
                let (id, roles, session) = user.clone().unwrap_or_default();
                args.push(Value::Struct(vec![
                    ("id".into(), Value::Int(i128::from(id))),
                    (
                        "roles".into(),
                        Value::List(roles.into_iter().map(Value::Str).collect()),
                    ),
                    ("session".into(), Value::Str(session)),
                ]));
            }
            Input::Capability(cap) => args.push(Value::Cap(cap.clone())),
            Input::Lang => {
                let code = language_of(loaded, query);
                let owner = loaded
                    .modules
                    .iter()
                    .position(|m| m.name == crate::i18n::FEATURE);
                match owner.map(|i| {
                    irq_interp::call_in(&loaded.modules, i, "pick", vec![Value::Str(code)], 10_000)
                }) {
                    Some(Outcome::Ok(v)) => args.push(v),
                    _ => return __rt_trap("the language could not be chosen", &route.path),
                }
            }
        }
    }
    // A route with `db: Db` runs in one transaction: `ok` commits, `err` and
    // traps roll back.
    let outcome = if route.uses_db() {
        if let Err(e) = __rt_db_begin(route.writes_db) {
            return __rt_trap(&format!("database: {e}"), &label);
        }
        let outcome = irq_interp::call_with_db(
            &loaded.modules,
            index,
            &route.function,
            args,
            STEP_BUDGET,
            &mut Sqlite,
        );
        if !__rt_db_end(matches!(outcome, Outcome::Ok(_))) {
            return __rt_trap("database: the commit failed", &label);
        }
        outcome
    } else {
        // Without a database the native host still serves passwords and HTTP.
        irq_interp::call_with_db(
            &loaded.modules,
            index,
            &route.function,
            args,
            STEP_BUDGET,
            &mut Sqlite,
        )
    };
    match outcome {
        Outcome::Ok(_) if route.output == "()" => __RtResponse::no_content(),
        Outcome::Ok(Value::Str(page)) if route.output == "Html" => __RtResponse::html(200, page),
        Outcome::Ok(Value::Str(to)) if route.output == "Redirect" => __RtResponse::redirect(&to),
        Outcome::Ok(Value::Str(id)) if route.output == "Download" => {
            crate::http_runtime::__rt_upload_response(&id)
        }
        Outcome::Ok(Value::Str(topic)) if route.output == "EventStream" => {
            crate::http_runtime::__rt_event_stream(&topic)
        }
        Outcome::Ok(v) => __RtResponse::json(200, irq_interp::encode_json(&v)),
        Outcome::Err(failure) => {
            let error = Value::Enum {
                variant: failure.tag.clone(),
                payload: None,
            };
            let status = match irq_interp::call_in(
                &loaded.modules,
                index,
                "status",
                vec![error],
                STEP_BUDGET,
            ) {
                Outcome::Ok(Value::Int(code)) if (400..=599).contains(&code) => code as u16,
                _ => 500,
            };
            __RtResponse::failure(status, &failure.tag, failure.message.as_deref())
        }
        Outcome::Trap(trap) => __rt_trap(&format!("{trap:?}"), &label),
    }
}
