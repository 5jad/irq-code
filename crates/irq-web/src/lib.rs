//! `irq-web`: the IRQ web framework (phase W2), as designed in
//! `docs/framework/05-project-layout.md` and `06-api-design.md`.
//!
//! An app is a directory with `irq.toml` and `app/<feature>/`. Each feature is
//! compiled as **one module** named after its folder: `model.irq`, `service.irq`,
//! `errors.irq` and every file under `routes/` share one namespace. Route files
//! hold only HTTP methods (`pub fn get/post/put/patch/delete`) and their
//! `Path`/`Query`/`Payload` structs; those are renamed internally (`__r3_post`,
//! `__r3_Payload`) so files do not clash, and diagnostics show the written names.
//!
//! The URL of a route is the feature name (`order_items` → `/order-items`; the
//! `root` feature is `/`) followed by the file's path under `routes/`
//! (`index.irq` is the folder itself; `[id].irq` is a parameter).
//!
//! The server is generated Rust with a small HTTP/1.1 server on the standard
//! library only (generated code is compiled by plain `rustc`).

#![forbid(unsafe_code)]

pub mod audit;
mod database;
#[allow(non_camel_case_types, dead_code, clippy::all)]
mod db_runtime;
pub mod dev;
mod map;
pub mod openapi;
pub mod scaffold;
pub mod statics;
pub mod testing;
pub use map::{explain_json, map_json};
#[allow(non_camel_case_types, dead_code, clippy::all)]
mod http_runtime;
mod i18n;
mod server;

use irq_ast::{EnumDef, Module, Variant};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

pub use server::emit_server;

pub const METHODS: &[&str] = &["get", "post", "put", "patch", "delete"];
const MAX_FILES: usize = 1024;
/// The folder of pure types and rules every feature may use.
const SHARED: &str = "shared";
const MAX_FILE_BYTES: u64 = 1_048_576;

/// A problem in a web app: a file (relative to the app root), an optional line
/// and byte span, a stable code and a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebDiagnostic {
    pub code: &'static str,
    pub kind: &'static str,
    pub file: Option<Box<Path>>,
    pub line: Option<usize>,
    pub span: Option<(usize, usize)>,
    pub message: String,
}

impl WebDiagnostic {
    fn web(file: Option<PathBuf>, line: Option<usize>, message: String) -> Self {
        WebDiagnostic {
            code: "E0600",
            kind: "web_error",
            file: file.map(PathBuf::into_boxed_path),
            line,
            span: None,
            message,
        }
    }
}

/// What one route parameter receives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// `path: Path` — fields filled from `[name]` URL segments.
    Path(Vec<(String, String)>),
    /// `query: Query` — fields filled from the query string.
    Query(Vec<(String, String)>),
    /// `payload: Payload` — the request body, decoded as JSON; its fields.
    /// (`body` is a reserved word: the `body:` section.)
    Payload(Vec<(String, String)>),
    /// A capability granted by the runtime (`Clock`, `Env`).
    Capability(String),
    /// `lang: i18n.Lang` — the visitor's language: `?lang=` when it is one
    /// of the app's, else the best of `Accept-Language`, else the default.
    Lang,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub method: String,
    /// `/orders/:id/cancel`
    pub path: String,
    /// URL segments: `Ok(literal)` or `Err(parameter name)`.
    pub segments: Vec<Result<String, String>>,
    pub feature: String,
    /// Internal function name in the feature module (`__r2_get`).
    pub function: String,
    /// File relative to the app root.
    pub file: PathBuf,
    pub line: usize,
    pub inputs: Vec<(String, Input)>,
    /// IRQ success type; `()` answers 204.
    pub output: String,
    pub errors: Vec<String>,
    /// Declares `writes: db`: its transaction takes the write lock at once.
    pub writes_db: bool,
    /// `none`, `user` or `role(name)`.
    pub auth: String,
    /// The newtypes among its path, query and form fields, by the type as written.
    pub newtypes: Vec<(String, NewtypeInput)>,
    /// `cache: 60s`: seconds its answer is kept and may be reused.
    pub cache: Option<u32>,
}

/// A path, query or form field of a newtype (`Email`): read as its base, then
/// built with the type's constructor, which runs its `check:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewtypeInput {
    /// The feature that declares it.
    pub feature: String,
    pub name: String,
    /// `str`, an integer type, `dec` or `bool`.
    pub base: String,
    pub checked: bool,
}

impl Route {
    /// Takes `lang: i18n.Lang`.
    pub fn takes_lang(&self) -> bool {
        self.inputs.iter().any(|(_, i)| *i == Input::Lang)
    }

    /// The newtype a field type (`Email`, `accounts.Email`) names, if any.
    pub fn newtype(&self, ty: &str) -> Option<&NewtypeInput> {
        self.newtypes.iter().find(|(t, _)| t == ty).map(|(_, n)| n)
    }

    /// The names that a path, query or form field reads: scalars and these newtypes.
    pub fn newtype_names(&self) -> Vec<&str> {
        self.newtypes.iter().map(|(t, _)| t.as_str()).collect()
    }

    /// Public and not a GET: a built server counts it against
    /// `public_writes_per_minute`.
    pub fn limited(&self) -> bool {
        self.auth == "none" && !self.method.eq_ignore_ascii_case("get")
    }

    pub fn uses_db(&self) -> bool {
        self.inputs
            .iter()
            .any(|(_, i)| *i == Input::Capability("Db".into()))
    }
}

#[derive(Debug, Clone)]
pub struct Feature {
    pub name: String,
    pub module: Module,
    /// Where each item came from: function, struct or enum name → file.
    pub origins: BTreeMap<String, PathBuf>,
    pub has_status: bool,
}

#[derive(Debug, Clone)]
pub struct WebApp {
    pub root: PathBuf,
    pub name: String,
    pub port: u16,
    pub features: Vec<Feature>,
    pub routes: Vec<Route>,
    /// The SQLite file, relative to where the server runs (`[database] path`).
    pub database: String,
    /// `db/migrations/*.sql`, in order.
    pub migrations: Vec<Migration>,
    /// `[secrets] names`: the only secrets the app may read.
    pub secrets: Vec<String>,
    /// The other `[web]` settings.
    pub web: WebSettings,
    /// `[http] allow`: the only hosts `http_get`/`http_post` may reach.
    pub http: Vec<String>,
    /// For `engine = "postgres"`: the environment variable that holds the URL.
    pub postgres: Option<String>,
    /// The files of `static/`, served at `/static/...`.
    pub statics: Vec<statics::StaticFile>,
    /// `[uploads]`: where files sent with forms are kept, and which.
    pub uploads: UploadSettings,
    /// `[mail]`: who sends, where messages wait, and how they leave.
    pub mail: MailSettings,
    /// `[jobs.<name>]`: functions the server runs on a schedule.
    pub jobs: Vec<Job>,
    /// `[i18n] languages`: the default first; empty without translations.
    pub languages: Vec<String>,
    /// Problems that do not stop the app (a translation a language lacks).
    pub warnings: Vec<WebDiagnostic>,
}

/// `[mail]` in irq.toml.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MailSettings {
    /// `from = "Shop <noreply@shop.example>"`; needed by an app that sends mail.
    pub from: Option<String>,
    /// The outbox folder (relative like `[database] path`): `data/outbox`.
    pub outbox: String,
    /// `smtp = "smtp.example.com:465"`; without it mail stays in the outbox.
    pub smtp: Option<String>,
    /// Names of the environment variables with the SMTP user and password.
    pub user_secret: Option<String>,
    pub password_secret: Option<String>,
}

/// One `[jobs.<name>]`: `run` names a public function of a feature's service
/// (`feature.function`), run every `every` seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub name: String,
    pub feature: String,
    pub function: String,
    pub every_seconds: u64,
}

/// `[uploads]` in irq.toml.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadSettings {
    /// The folder (relative to where the server runs; to the app with `irq web dev`).
    pub dir: String,
    /// The largest request with files, in bytes.
    pub max_bytes: usize,
    /// Content types a file may have, read from its content.
    pub types: Vec<String>,
}

/// File types `[uploads] types` may list (see `__rt_sniff`).
pub const UPLOAD_TYPES: &[&str] = &[
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/webp",
    "application/pdf",
    "text/plain",
];

impl Default for UploadSettings {
    fn default() -> Self {
        UploadSettings {
            dir: "data/uploads".into(),
            max_bytes: 10 * 1024 * 1024,
            types: UPLOAD_TYPES[..4].iter().map(|t| t.to_string()).collect(),
        }
    }
}

/// One file of `db/migrations/`: `NNNN_<feature>_<what>.sql`. The feature owns
/// the tables the migration creates.
#[derive(Debug, Clone)]
pub struct Migration {
    pub name: String,
    pub file: PathBuf,
    pub feature: String,
    pub sql: String,
}

// ------------------------------------------------------------------ manifest

/// What `irq.toml` says.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Manifest {
    name: String,
    port: u16,
    database: Option<String>,
    secrets: Vec<String>,
    web: WebSettings,
    http: Vec<String>,
    postgres: Option<String>,
    uploads: UploadSettings,
    mail: MailSettings,
    jobs: Vec<Job>,
    languages: Vec<String>,
}

/// `[web]` settings past the port. The defaults are the safe ones; `irq web
/// audit` lists any that is raised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebSettings {
    pub max_body_bytes: usize,
    pub timeout_ms: u64,
    pub max_connections: usize,
    /// Origins allowed to call the API from a browser, exactly (`https://app.example`).
    pub cors: Vec<String>,
    /// Requests per minute a client may send to a public route that is not a GET.
    pub public_writes_per_minute: u32,
    /// Behind a reverse proxy on the same machine: the client is the last
    /// `X-Forwarded-For` address of a connection from a loopback address.
    pub behind_proxy: bool,
    /// Pages may run WebAssembly from `static/` (CSP `'wasm-unsafe-eval'`).
    pub wasm: bool,
    /// `[http] timeout_seconds`: how long an outgoing request may take.
    pub http_timeout_seconds: u64,
    /// `[http] max_reply_kib`, in bytes: the largest reply an outgoing request reads.
    pub http_max_reply_bytes: u64,
}

impl Default for WebSettings {
    fn default() -> Self {
        WebSettings {
            max_body_bytes: 1024 * 1024,
            timeout_ms: 10_000,
            max_connections: 256,
            cors: Vec::new(),
            public_writes_per_minute: 20,
            behind_proxy: false,
            wasm: false,
            http_timeout_seconds: 10,
            http_max_reply_bytes: 1024 * 1024,
        }
    }
}

/// `["a", "b"]` on one line.
fn string_list(value: &str) -> Option<Vec<String>> {
    let inner = value.strip_prefix('[')?.strip_suffix(']')?;
    inner
        .split(',')
        .map(str::trim)
        .filter(|i| !i.is_empty())
        .map(|item| {
            item.strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .map(str::to_owned)
        })
        .collect()
}

/// `https://host` or `http://host:port`: a scheme and a host, nothing else.
fn origin_ok(origin: &str) -> bool {
    let Some(rest) = origin
        .strip_prefix("https://")
        .or_else(|| origin.strip_prefix("http://"))
    else {
        return false;
    };
    let (host, port) = rest.split_once(':').unwrap_or((rest, ""));
    !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
        && (port.is_empty() || port.parse::<u16>().is_ok_and(|p| p > 0))
}

/// `[package]` with `name`, an optional `[web]` with `port`, and an optional
/// `[database]` with `path`. Anything else is rejected, not ignored.
fn parse_manifest(text: &str) -> Result<Manifest, String> {
    let mut table = "";
    let mut name = None;
    let mut port = 8080u16;
    let mut database = None;
    let mut postgres: Option<String> = None;
    let mut url_secret: Option<String> = None;
    let mut secrets: Vec<String> = Vec::new();
    let mut web = WebSettings::default();
    let mut http: Vec<String> = Vec::new();
    let mut uploads = UploadSettings::default();
    let mut mail = MailSettings {
        outbox: "data/outbox".into(),
        ..MailSettings::default()
    };
    let mut jobs: Vec<Job> = Vec::new();
    let mut languages: Vec<String> = Vec::new();
    let quoted = |value: &str| -> Option<String> {
        value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .filter(|v| !v.contains('"') && !v.contains('\\'))
            .map(str::to_owned)
    };
    let variable = |value: &str| -> Option<String> {
        quoted(value).filter(|v| {
            v.starts_with(|c: char| c.is_ascii_uppercase())
                && v.chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        })
    };
    let number = |value: &str, key: &str, low: u64, high: u64| -> Result<u64, String> {
        value
            .parse::<u64>()
            .ok()
            .filter(|n| (low..=high).contains(n))
            .ok_or_else(|| format!("`{key}` must be a number from {low} to {high}"))
    };
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        let at = index + 1;
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(t) = [
            "package", "web", "database", "secrets", "http", "uploads", "mail", "i18n",
        ]
        .into_iter()
        .find(|t| line == format!("[{t}]"))
        {
            table = t;
            continue;
        }
        if let Some(name) = line
            .strip_prefix("[jobs.")
            .and_then(|r| r.strip_suffix(']'))
        {
            if !is_ident(name) || jobs.iter().any(|j| j.name == name) {
                return Err(format!(
                    "irq.toml line {at}: [jobs.{name}]: a job's name is snake_case and used once"
                ));
            }
            jobs.push(Job {
                name: name.to_owned(),
                feature: String::new(),
                function: String::new(),
                every_seconds: 0,
            });
            table = "job";
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(format!(
                "irq.toml line {at}: expected `key = value` or a table"
            ));
        };
        let (key, value) = (key.trim(), value.trim());
        match (table, key) {
            ("package", "name") => {
                let v = value
                    .strip_prefix('"')
                    .and_then(|v| v.strip_suffix('"'))
                    .filter(|v| {
                        !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    })
                    .ok_or_else(|| {
                        format!("irq.toml line {at}: `name` must be a quoted identifier")
                    })?;
                name = Some(v.to_owned());
            }
            ("database", "engine") => match value {
                "\"sqlite\"" => {}
                "\"postgres\"" => {
                    postgres.get_or_insert_with(String::new);
                }
                _ => {
                    return Err(format!(
                        "irq.toml line {at}: `engine` is \"sqlite\" (the default) or \"postgres\""
                    ));
                }
            },
            ("database", "url_secret") => {
                let v = value
                    .strip_prefix('"')
                    .and_then(|v| v.strip_suffix('"'))
                    .filter(|v| {
                        v.starts_with(|c: char| c.is_ascii_uppercase())
                            && v.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                    })
                    .ok_or_else(|| {
                        format!(
                            "irq.toml line {at}: `url_secret` names the environment variable that holds the URL, such as \"DATABASE_URL\" (never the URL itself)"
                        )
                    })?;
                url_secret = Some(v.to_owned());
            }
            ("database", "path") => {
                let v = value
                    .strip_prefix('"')
                    .and_then(|v| v.strip_suffix('"'))
                    .filter(|v| !v.is_empty() && !v.contains(['"', '\\']))
                    .ok_or_else(|| {
                        format!("irq.toml line {at}: `path` must be a quoted file path")
                    })?;
                database = Some(v.to_owned());
            }
            ("secrets", "names") => {
                let inner = value
                    .strip_prefix('[')
                    .and_then(|v| v.strip_suffix(']'))
                    .ok_or_else(|| {
                        format!("irq.toml line {at}: `names` is a list: [\"API_KEY\", ...]")
                    })?;
                for item in inner.split(',').map(str::trim).filter(|i| !i.is_empty()) {
                    let name = item
                        .strip_prefix('"')
                        .and_then(|v| v.strip_suffix('"'))
                        .filter(|v| {
                            v.starts_with(|c: char| c.is_ascii_uppercase())
                                && v.chars().all(|c| {
                                    c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'
                                })
                        })
                        .ok_or_else(|| {
                            format!(
                                "irq.toml line {at}: {item}: a secret is named like an environment variable, `\"API_KEY\"`"
                            )
                        })?;
                    if secrets.iter().any(|s| s == name) {
                        return Err(format!("irq.toml line {at}: secret {name} is listed twice"));
                    }
                    secrets.push(name.to_owned());
                }
            }
            ("http", "allow") => {
                let hosts = string_list(value).ok_or_else(|| {
                    format!("irq.toml line {at}: `allow` is a list: [\"api.example.com\"]")
                })?;
                if let Some(bad) = hosts.iter().find(|h| !origin_ok(&format!("https://{h}"))) {
                    return Err(format!(
                        "irq.toml line {at}: {bad:?}: list hosts exactly, such as \"api.example.com\" or \"localhost:8080\" (no scheme, no `*`, no path)"
                    ));
                }
                http = hosts.iter().map(|h| h.to_ascii_lowercase()).collect();
            }
            ("mail", "from") => {
                let from = quoted(value).filter(|f| {
                    let address = match (f.rfind('<'), f.rfind('>')) {
                        (Some(o), Some(c)) if o < c && c == f.len() - 1 => &f[o + 1..c],
                        _ => f.as_str(),
                    };
                    http_runtime::__rt_mail_address_ok(address) && !f.chars().any(char::is_control)
                });
                mail.from = Some(from.ok_or_else(|| {
                    format!("irq.toml line {at}: `from` is an address: \"noreply@shop.example\" or \"Shop <noreply@shop.example>\"")
                })?);
            }
            ("mail", "outbox") => {
                mail.outbox = quoted(value).filter(|v| !v.is_empty()).ok_or_else(|| {
                    format!("irq.toml line {at}: `outbox` must be a quoted folder path")
                })?;
            }
            ("mail", "smtp") => {
                let server = quoted(value)
                    .filter(|v| {
                        v.rsplit_once(':').is_some_and(|(host, port)| {
                            !host.is_empty()
                                && port.parse::<u16>().is_ok_and(|p| p > 0)
                                && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
                        })
                    })
                    .ok_or_else(|| {
                        format!("irq.toml line {at}: `smtp` is a host and port, such as \"smtp.example.com:465\" (TLS) or \"localhost:1025\"")
                    })?;
                mail.smtp = Some(server);
            }
            ("mail", "user_secret") | ("mail", "password_secret") => {
                let name = variable(value).ok_or_else(|| {
                    format!("irq.toml line {at}: `{key}` names an environment variable, such as \"SMTP_USER\" (never the value)")
                })?;
                if key == "user_secret" {
                    mail.user_secret = Some(name);
                } else {
                    mail.password_secret = Some(name);
                }
            }
            ("job", "run") => {
                let target = quoted(value)
                    .and_then(|v| {
                        let (f, function) = v.split_once('.')?;
                        (is_ident(f) && is_ident(function)).then(|| (f.to_owned(), function.to_owned()))
                    })
                    .ok_or_else(|| {
                        format!("irq.toml line {at}: `run` names a public function of a feature's service: \"photos.cleanup\"")
                    })?;
                let job = jobs.last_mut().expect("a [jobs.x] table is open");
                job.feature = target.0;
                job.function = target.1;
            }
            ("job", "every") => {
                let text = quoted(value).unwrap_or_default();
                let (n, unit) = text.split_at(
                    text.find(|c: char| !c.is_ascii_digit())
                        .unwrap_or(text.len()),
                );
                let seconds = n.parse::<u64>().ok().and_then(|n| {
                    let factor = match unit {
                        "s" => 1,
                        "m" => 60,
                        "h" => 3_600,
                        "d" => 86_400,
                        _ => return None,
                    };
                    n.checked_mul(factor)
                });
                let job = jobs.last_mut().expect("a [jobs.x] table is open");
                job.every_seconds = seconds.filter(|s| (10..=30 * 86_400).contains(s)).ok_or_else(|| {
                    format!("irq.toml line {at}: `every` is a time such as \"30s\", \"5m\", \"1h\" or \"1d\", from 10 seconds to 30 days")
                })?;
            }
            ("uploads", "dir") => {
                uploads.dir = value
                    .strip_prefix('"')
                    .and_then(|v| v.strip_suffix('"'))
                    .filter(|v| !v.is_empty() && !v.contains(['"', '\\']))
                    .ok_or_else(|| {
                        format!("irq.toml line {at}: `dir` must be a quoted folder path")
                    })?
                    .to_owned();
            }
            ("uploads", "max_bytes") => {
                uploads.max_bytes = number(value, key, 1, 1024 * 1024 * 1024)
                    .map_err(|m| format!("irq.toml line {at}: {m}"))?
                    as usize;
            }
            ("uploads", "types") => {
                let types = string_list(value).ok_or_else(|| {
                    format!(
                        "irq.toml line {at}: `types` is a list: [\"image/png\", \"image/jpeg\"]"
                    )
                })?;
                if let Some(bad) = types.iter().find(|t| !UPLOAD_TYPES.contains(&t.as_str())) {
                    return Err(format!(
                        "irq.toml line {at}: {bad:?} is not a type uploads can have; the types are {}",
                        UPLOAD_TYPES.join(", ")
                    ));
                }
                uploads.types = types;
            }
            ("web", "max_body_bytes") => {
                web.max_body_bytes = number(value, key, 1, 64 * 1024 * 1024)
                    .map_err(|m| format!("irq.toml line {at}: {m}"))?
                    as usize;
            }
            ("http", "timeout_seconds") => {
                web.http_timeout_seconds =
                    number(value, key, 1, 300).map_err(|m| format!("irq.toml line {at}: {m}"))?;
            }
            ("http", "max_reply_kib") => {
                web.http_max_reply_bytes = number(value, key, 1, 16 * 1024)
                    .map_err(|m| format!("irq.toml line {at}: {m}"))?
                    * 1024;
            }
            ("web", "timeout_ms") => {
                web.timeout_ms = number(value, key, 100, 300_000)
                    .map_err(|m| format!("irq.toml line {at}: {m}"))?;
            }
            ("web", "max_connections") => {
                web.max_connections = number(value, key, 1, 65_535)
                    .map_err(|m| format!("irq.toml line {at}: {m}"))?
                    as usize;
            }
            ("web", "public_writes_per_minute") => {
                web.public_writes_per_minute = number(value, key, 1, 10_000)
                    .map_err(|m| format!("irq.toml line {at}: {m}"))?
                    as u32;
            }
            ("web", "behind_proxy") => {
                web.behind_proxy = match value {
                    "true" => true,
                    "false" => false,
                    _ => {
                        return Err(format!(
                            "irq.toml line {at}: `behind_proxy` is true or false"
                        ));
                    }
                };
            }
            ("web", "wasm") => {
                web.wasm = match value {
                    "true" => true,
                    "false" => false,
                    _ => return Err(format!("irq.toml line {at}: `wasm` is true or false")),
                };
            }
            ("web", "cors") => {
                let origins = string_list(value).ok_or_else(|| {
                    format!("irq.toml line {at}: `cors` is a list: [\"https://app.example\"]")
                })?;
                if let Some(bad) = origins.iter().find(|o| !origin_ok(o)) {
                    return Err(format!(
                        "irq.toml line {at}: {bad:?}: an origin is a scheme and a host, such as \"https://app.example\" (no `*`, no path)"
                    ));
                }
                web.cors = origins;
            }
            ("i18n", "languages") => {
                let list = string_list(value)
                    .filter(|l| !l.is_empty() && l.iter().all(|c| i18n::code_ok(c)))
                    .ok_or_else(|| {
                        format!(
                            "irq.toml line {at}: `languages` lists language codes, the default first: [\"ar\", \"en\"]"
                        )
                    })?;
                if list.iter().enumerate().any(|(i, c)| list[..i].contains(c)) {
                    return Err(format!("irq.toml line {at}: a language is listed twice"));
                }
                languages = list;
            }
            ("web", "port") => {
                port = value
                    .parse()
                    .map_err(|_| format!("irq.toml line {at}: `port` must be 0..65535"))?;
            }
            _ => {
                return Err(format!(
                    "irq.toml line {at}: unknown key `{key}` in [{table}]"
                ));
            }
        }
    }
    if mail.user_secret.is_some() != mail.password_secret.is_some() {
        return Err(
            "irq.toml: [mail] needs both `user_secret` and `password_secret`, or neither".into(),
        );
    }
    if mail.smtp.is_some() && mail.from.is_none() {
        return Err("irq.toml: [mail] `smtp` needs `from`".into());
    }
    for job in &jobs {
        if job.function.is_empty() || job.every_seconds == 0 {
            return Err(format!(
                "irq.toml: [jobs.{}] needs `run = \"feature.function\"` and `every = \"1h\"`",
                job.name
            ));
        }
    }
    let postgres = match (postgres, url_secret) {
        (None, None) => None,
        (Some(_), Some(secret)) if database.is_none() => Some(secret),
        (Some(_), Some(_)) => {
            return Err(
                "irq.toml: a PostgreSQL database has no `path`; its address comes from `url_secret`"
                    .into(),
            );
        }
        (Some(_), None) => {
            return Err(
                "irq.toml: engine = \"postgres\" needs url_secret = \"DATABASE_URL\" (the variable that holds the URL)"
                    .into(),
            );
        }
        (None, Some(_)) => {
            return Err("irq.toml: `url_secret` is for engine = \"postgres\"".into());
        }
    };
    Ok(Manifest {
        name: name
            .ok_or("irq.toml needs `[package]` with `name`")?
            .to_owned(),
        port,
        database,
        secrets,
        web,
        http,
        postgres,
        uploads,
        mail,
        jobs,
        languages,
    })
}

// ----------------------------------------------------------------- discovery

thread_local! {
    /// Editor buffers that replace files on disk (`load_with`).
    static OVERLAY: std::cell::RefCell<BTreeMap<PathBuf, String>> =
        const { std::cell::RefCell::new(BTreeMap::new()) };
}

/// Like [`load`], but the given files (relative to the app) are read from the
/// given texts instead of the disk: an editor's unsaved buffers.
pub fn load_with(root: &Path, buffers: &[(PathBuf, String)]) -> Result<WebApp, Vec<WebDiagnostic>> {
    OVERLAY.with(|o| *o.borrow_mut() = buffers.iter().cloned().collect());
    let result = load(root);
    OVERLAY.with(|o| o.borrow_mut().clear());
    result
}

fn read(root: &Path, relative: &Path) -> Result<String, WebDiagnostic> {
    if let Some(text) = OVERLAY.with(|o| o.borrow().get(relative).cloned()) {
        return Ok(text.replace("\r\n", "\n"));
    }
    let full = root.join(relative);
    let meta = std::fs::symlink_metadata(&full).map_err(|e| {
        WebDiagnostic::web(Some(relative.to_owned()), None, format!("cannot read: {e}"))
    })?;
    if meta.file_type().is_symlink() {
        return Err(WebDiagnostic::web(
            Some(relative.to_owned()),
            None,
            "symbolic links are not allowed in an app".into(),
        ));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(WebDiagnostic::web(
            Some(relative.to_owned()),
            None,
            format!("file exceeds {MAX_FILE_BYTES} bytes"),
        ));
    }
    std::fs::read_to_string(&full)
        .map(|s| s.replace("\r\n", "\n"))
        .map_err(|e| {
            WebDiagnostic::web(Some(relative.to_owned()), None, format!("cannot read: {e}"))
        })
}

fn is_ident(s: &str) -> bool {
    let mut c = s.chars();
    matches!(c.next(), Some(x) if x.is_ascii_lowercase())
        && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '_')
}

/// Route files under `dir` (relative to the app root), sorted.
fn route_files(root: &Path, dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), WebDiagnostic> {
    let mut entries: Vec<_> = std::fs::read_dir(root.join(dir))
        .map_err(|e| WebDiagnostic::web(Some(dir.to_owned()), None, format!("cannot list: {e}")))?
        .filter_map(Result::ok)
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let relative = dir.join(&name);
        let kind = entry.file_type().map_err(|e| {
            WebDiagnostic::web(Some(relative.clone()), None, format!("cannot read: {e}"))
        })?;
        if kind.is_symlink() {
            return Err(WebDiagnostic::web(
                Some(relative),
                None,
                "symbolic links are not allowed in an app".into(),
            ));
        }
        if kind.is_dir() {
            route_files(root, &relative, out)?;
        } else if name.ends_with(".irq") {
            out.push(relative);
        }
        if out.len() > MAX_FILES {
            return Err(WebDiagnostic::web(
                None,
                None,
                format!("more than {MAX_FILES} route files"),
            ));
        }
    }
    Ok(())
}

/// The URL segments of a route file path relative to `routes/`.
fn segments_of(relative: &Path) -> Result<Vec<Result<String, String>>, String> {
    let mut parts: Vec<String> = relative
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    let last = parts.pop().unwrap_or_default();
    parts.push(last.trim_end_matches(".irq").to_owned());
    if parts.last().is_some_and(|p| p == "index") {
        parts.pop();
    }
    parts
        .into_iter()
        .map(|p| {
            if let Some(param) = p.strip_prefix('[').and_then(|p| p.strip_suffix(']')) {
                if is_ident(param) {
                    Ok(Err(param.to_owned()))
                } else {
                    Err(format!("`[{param}]`: a URL parameter is `[snake_case]`"))
                }
            } else if !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                && p != "index"
            {
                Ok(Ok(p))
            } else {
                Err(format!(
                    "`{p}`: route file and folder names use lowercase letters, digits and `-` (or `[param]`)"
                ))
            }
        })
        .collect()
}

// ------------------------------------------------------------------ building

/// Rewrites the method functions and `Path`/`Query`/`Payload` structs of route file
/// `index` to internal names, so route files of one feature do not clash.
fn mangle_route_file(module: &mut Module, index: usize) {
    let rename = |ty: &str| -> String {
        if matches!(ty, "Path" | "Query" | "Payload") {
            format!("__r{index}_{ty}")
        } else {
            ty.to_owned()
        }
    };
    for s in &mut module.structs {
        s.name = rename(&s.name);
    }
    for f in &mut module.functions {
        f.name = format!("__r{index}_{}", f.name);
        for p in &mut f.parameters {
            p.ty = rename(&p.ty);
        }
    }
}

/// Shows written names instead of internal ones in a message.
pub fn unmangle(message: &str) -> String {
    let mut out = String::new();
    let mut rest = message;
    while let Some(at) = rest.find("__r") {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 3..];
        let digits = tail.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 && tail[digits..].starts_with('_') {
            rest = &tail[digits + 1..];
        } else {
            out.push_str("__r");
            rest = tail;
        }
    }
    out.push_str(rest);
    out
}

/// `Email` or `accounts.Email`: a name that may be a newtype (resolved once
/// every feature is loaded).
fn names_a_type(ty: &str) -> bool {
    let local = ty.rsplit('.').next().unwrap_or(ty);
    local.starts_with(|c: char| c.is_ascii_uppercase()) && ty != "Upload" && !ty.contains('<')
}

/// Finds the newtypes that routes read from paths, queries and forms; a path
/// or query field naming anything else is a problem.
fn resolve_route_newtypes(
    features: &[Feature],
    routes: &mut [Route],
    problems: &mut Vec<WebDiagnostic>,
) {
    for route in routes.iter_mut() {
        let mut found: Vec<(String, NewtypeInput)> = Vec::new();
        for (_, input) in &route.inputs {
            let (fields, what, strict) = match input {
                Input::Path(fields) => (fields, "Path", true),
                Input::Query(fields) => (fields, "Query", true),
                Input::Payload(fields) => (fields, "Payload", false),
                Input::Capability(_) | Input::Lang => continue,
            };
            for (field, ty) in fields {
                let inner = irq_ast::opt_element(ty).unwrap_or(ty);
                if !names_a_type(inner) || found.iter().any(|(t, _)| t == inner) {
                    continue;
                }
                let (feature, name) = inner
                    .split_once('.')
                    .unwrap_or((route.feature.as_str(), inner));
                let def = features
                    .iter()
                    .find(|f| f.name == feature)
                    .and_then(|f| f.module.newtypes.iter().find(|n| n.name == name));
                match def {
                    Some(def) => found.push((
                        inner.to_owned(),
                        NewtypeInput {
                            feature: feature.to_owned(),
                            name: name.to_owned(),
                            base: def.base.clone(),
                            checked: def.check.is_some(),
                        },
                    )),
                    None if strict => problems.push(WebDiagnostic::web(
                        Some(route.file.clone()),
                        Some(route.line),
                        format!(
                            "`{what}.{field}`: `{inner}` is not a `type` over `str`, an integer type, `dec` or `bool`"
                        ),
                    )),
                    None => {}
                }
            }
        }
        route.newtypes = found;
    }
}

fn type_is(ty: &str, allowed: &[&str]) -> bool {
    allowed.contains(&ty) || irq_ast::opt_element(ty).is_some_and(|inner| allowed.contains(&inner))
}

/// Loads, builds and checks the app at `root`. All problems are returned together.
pub fn load(root: &Path) -> Result<WebApp, Vec<WebDiagnostic>> {
    let manifest = read(root, Path::new("irq.toml")).map_err(|e| vec![e])?;
    let Manifest {
        name,
        port,
        database,
        secrets,
        web,
        http,
        postgres,
        uploads,
        mail,
        jobs,
        languages,
    } = parse_manifest(&manifest)
        .map_err(|m| vec![WebDiagnostic::web(Some("irq.toml".into()), None, m)])?;
    let app_dir = Path::new("app");
    let mut feature_names: Vec<String> = std::fs::read_dir(root.join(app_dir))
        .map_err(|e| {
            vec![WebDiagnostic::web(
                Some(app_dir.to_owned()),
                None,
                format!("an app needs an `app/` folder: {e}"),
            )]
        })?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    feature_names.sort();
    let mut problems = Vec::new();
    let mut features = Vec::new();
    let mut routes = Vec::new();
    for feature in &feature_names {
        let dir = app_dir.join(feature);
        if feature == i18n::FEATURE {
            problems.push(WebDiagnostic::web(
                Some(dir.clone()),
                None,
                "`i18n` is made from locales/*.toml (`[i18n]` in irq.toml); name this feature otherwise".into(),
            ));
            continue;
        }
        if feature == "static" {
            problems.push(WebDiagnostic::web(
                Some(dir.clone()),
                None,
                "`/static/...` is the app's static/ folder; name this feature otherwise".into(),
            ));
            continue;
        }
        if !is_ident(feature) {
            problems.push(WebDiagnostic::web(
                Some(dir.clone()),
                None,
                format!("feature folder `{feature}`: use snake_case (lowercase, digits, `_`)"),
            ));
            continue;
        }
        match build_feature(root, feature, &dir) {
            Ok((f, mut r)) => {
                features.push(f);
                routes.append(&mut r);
            }
            Err(mut errors) => problems.append(&mut errors),
        }
    }
    // The server answers `/metrics` itself (Prometheus, for this machine only).
    for route in &routes {
        if route.path == "/metrics" {
            problems.push(WebDiagnostic::web(
                Some(route.file.clone()),
                Some(route.line),
                "`/metrics` is answered by the server itself (Prometheus); choose another path"
                    .into(),
            ));
        }
    }
    // Unrecognised files directly in a feature folder.
    for feature in &features {
        let dir = app_dir.join(&feature.name);
        if let Ok(entries) = std::fs::read_dir(root.join(&dir)) {
            for entry in entries.filter_map(Result::ok) {
                let file = entry.file_name().to_string_lossy().into_owned();
                if feature.name == SHARED {
                    if file != "model.irq" {
                        problems.push(WebDiagnostic::web(
                            Some(dir.join(&file)),
                            None,
                            "app/shared/ holds only model.irq: pure types and rules that features share".into(),
                        ));
                    }
                    continue;
                }
                let allowed = matches!(
                    file.as_str(),
                    "model.irq" | "service.irq" | "errors.irq" | "routes" | "tests.http.toml"
                );
                if !allowed {
                    problems.push(WebDiagnostic::web(
                        Some(dir.join(&file)),
                        None,
                        "a feature holds only model.irq, service.irq, errors.irq, routes/ and tests.http.toml".into(),
                    ));
                }
            }
        }
    }
    // Translations: the generated `i18n` feature.
    let mut warnings = Vec::new();
    if languages.is_empty() {
        if root.join("locales").is_dir() {
            problems.push(WebDiagnostic::web(
                Some("locales".into()),
                None,
                "locales/ needs `[i18n] languages = [\"ar\", \"en\"]` in irq.toml (the default first)".into(),
            ));
        }
    } else {
        match i18n::generate(root, &languages, &|file| read(root, file)) {
            Ok(generated) => match irq_parser::parse_unit(&generated.source, i18n::FEATURE) {
                Ok(module) => {
                    let mut origins = BTreeMap::new();
                    for e in &module.enums {
                        origins.insert(e.name.clone(), generated.file.clone());
                    }
                    for f in &module.functions {
                        origins.insert(f.name.clone(), generated.file.clone());
                    }
                    features.push(Feature {
                        name: i18n::FEATURE.into(),
                        module,
                        origins,
                        has_status: false,
                    });
                    warnings = generated.warnings;
                }
                Err(errors) => problems.extend(errors.into_iter().map(|e| {
                    WebDiagnostic::web(
                        Some(generated.file.clone()),
                        None,
                        format!("the translations do not make a module: {}", e.message),
                    )
                })),
            },
            Err(mut errors) => problems.append(&mut errors),
        }
    }
    check_shared_and_root(&features, &mut problems);
    resolve_route_newtypes(&features, &mut routes, &mut problems);
    if !problems.is_empty() {
        return Err(problems);
    }
    // Duplicate routes (two files cannot answer the same method and URL).
    let mut seen: BTreeMap<(String, String), PathBuf> = BTreeMap::new();
    for r in &routes {
        let shape: Vec<String> = r
            .segments
            .iter()
            .map(|s| match s {
                Ok(lit) => lit.clone(),
                Err(_) => ":".into(),
            })
            .collect();
        if let Some(other) = seen.insert((r.method.clone(), shape.join("/")), r.file.clone()) {
            problems.push(WebDiagnostic::web(
                Some(r.file.clone()),
                Some(r.line),
                format!(
                    "{} {} is also answered by {}",
                    r.method.to_uppercase(),
                    r.path,
                    other.display()
                ),
            ));
        }
    }
    check_features(&features, &mut problems);
    if !problems.is_empty() {
        return Err(problems);
    }
    // A literal segment wins over a parameter in the same place: `/tasks/all`
    // is not `/tasks/:id`. Otherwise the order is the files' order.
    routes.sort_by_key(|r| {
        r.segments
            .iter()
            .map(|s| u8::from(s.is_err()))
            .collect::<Vec<_>>()
    });
    let names: Vec<String> = features.iter().map(|f| f.name.clone()).collect();
    let migrations = database::load_migrations(root, &names)?;
    let statics = statics::load(root)?;
    let app = WebApp {
        root: root.to_owned(),
        database: database.unwrap_or_else(|| format!("data/{name}.db")),
        name,
        port,
        features,
        routes,
        migrations,
        secrets,
        web,
        http,
        postgres,
        statics,
        uploads,
        mail,
        jobs,
        languages,
        warnings,
    };
    // Every SQL literal, prepared against the schema the migrations build.
    let schema = database::build_schema(&app.migrations)?;
    if app.postgres.is_some() {
        database::check_portable(&app.migrations)?;
    }
    let modules = lower(&app).map_err(|m| vec![WebDiagnostic::web(None, None, m)])?;
    let mut problems = database::check_sql(&app, &modules, &schema);
    problems.extend(check_secrets(&app, &modules));
    problems.extend(check_hosts(&app, &modules));
    problems.extend(statics::check_references(&app, &modules));
    problems.extend(check_mail_and_jobs(&app, &modules));
    if problems.is_empty() {
        Ok(app)
    } else {
        Err(problems)
    }
}

/// Whether the app sends mail: some function takes `Mail` or calls `send_mail`.
pub fn needs_mail(modules: &[irq_hir::Module]) -> bool {
    modules.iter().any(|m| {
        m.functions.iter().any(|f| {
            let mut found = f
                .parameters
                .iter()
                .any(|(_, t)| *t == irq_hir::Type::Cap("Mail".into()));
            irq_hir::visit_expressions(f, &mut |e| {
                if let irq_hir::ExpressionKind::Intrinsic { name, .. } = &e.kind
                    && name == "send_mail"
                {
                    found = true;
                }
            });
            found
        })
    })
}

/// The capabilities a job may take, by parameter name, in this order.
pub const JOB_INPUTS: &[(&str, &str)] = &[
    ("clock", "Clock"),
    ("env", "Env"),
    ("secrets", "Secrets"),
    ("http", "Http"),
    ("uploads", "Uploads"),
    ("mail", "Mail"),
    ("db", "Db"),
];

/// The function a job runs, if `[jobs.x] run` names one.
pub fn job_function<'a>(app: &'a WebApp, job: &Job) -> Option<&'a irq_ast::Function> {
    app.features
        .iter()
        .find(|f| f.name == job.feature)?
        .module
        .functions
        .iter()
        .find(|f| f.name == job.function)
}

/// `[mail] from` for an app that sends mail; each job runs a public service
/// function that takes only capabilities, in order, and returns `()`.
fn check_mail_and_jobs(app: &WebApp, modules: &[irq_hir::Module]) -> Vec<WebDiagnostic> {
    let mut problems = Vec::new();
    let manifest = || Some(PathBuf::from("irq.toml"));
    if needs_mail(modules) && app.mail.from.is_none() {
        problems.push(WebDiagnostic::web(
            manifest(),
            None,
            "the app sends mail: say who from in irq.toml, [mail] from = \"noreply@app.example\""
                .into(),
        ));
    }
    for job in &app.jobs {
        let at = format!(
            "[jobs.{}] run = \"{}.{}\"",
            job.name, job.feature, job.function
        );
        let Some(feature) = app.features.iter().find(|f| f.name == job.feature) else {
            problems.push(WebDiagnostic::web(
                manifest(),
                None,
                format!("{at}: there is no feature `{}`", job.feature),
            ));
            continue;
        };
        let service = Path::new("app").join(&feature.name).join("service.irq");
        let Some(function) = job_function(app, job)
            .filter(|f| f.public && feature.origins.get(&f.name) == Some(&service))
        else {
            problems.push(WebDiagnostic::web(
                manifest(),
                None,
                format!(
                    "{at}: a job runs a `pub fn` of {}",
                    service.to_string_lossy().replace('\\', "/")
                ),
            ));
            continue;
        };
        let mut last = 0;
        for p in &function.parameters {
            match JOB_INPUTS
                .iter()
                .position(|(name, ty)| *name == p.name && *ty == p.ty)
            {
                Some(rank) if rank >= last => last = rank,
                _ => {
                    problems.push(WebDiagnostic::web(
                        Some(service.clone()),
                        Some(function.line),
                        format!(
                            "`{}` runs as job `{}`: it takes only {} (in that order), which the server grants",
                            function.name,
                            job.name,
                            JOB_INPUTS
                                .iter()
                                .map(|(n, t)| format!("`{n}: {t}`"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    ));
                    break;
                }
            }
        }
        if function.return_type != "()" {
            problems.push(WebDiagnostic::web(
                Some(service.clone()),
                Some(function.line),
                format!(
                    "`{}` runs as job `{}`: it returns `()` (or `() | err(...)`): nothing reads a job's result",
                    function.name, job.name
                ),
            ));
        }
    }
    problems
}

/// The literal start of a URL expression (`"https://api.x/" + id` gives
/// `https://api.x/`), if the expression starts with one.
pub(crate) fn url_prefix(e: &irq_hir::Expression) -> Option<&str> {
    match &e.kind {
        irq_hir::ExpressionKind::String(s) => Some(s),
        irq_hir::ExpressionKind::Binary { left, .. } => url_prefix(left),
        _ => None,
    }
}

/// The host a literal URL start names, when the start includes the whole
/// authority (`https://api.x/...`, or the whole literal URL).
pub(crate) fn literal_authority(e: &irq_hir::Expression) -> Option<Result<String, String>> {
    let prefix = url_prefix(e)?;
    let whole = matches!(e.kind, irq_hir::ExpressionKind::String(_));
    let rest = prefix.split_once("://").map_or(prefix, |(_, r)| r);
    if !whole && !rest.contains(['/', '?', '#']) {
        return None; // the host is not known until run time
    }
    Some(db_runtime::__rt_url_authority(prefix))
}

/// Every URL that starts with a literal reaches a host listed in `[http] allow`.
fn check_hosts(app: &WebApp, modules: &[irq_hir::Module]) -> Vec<WebDiagnostic> {
    let mut problems = Vec::new();
    for (index, feature) in app.features.iter().enumerate() {
        for f in &modules[index].functions {
            let file = feature
                .origins
                .get(&f.name)
                .cloned()
                .unwrap_or_else(|| Path::new("app").join(&feature.name));
            irq_hir::visit_expressions(f, &mut |e| {
                let irq_hir::ExpressionKind::Intrinsic { name, args, .. } = &e.kind else {
                    return;
                };
                if !matches!(
                    name.as_str(),
                    "http_get"
                        | "http_post"
                        | "http_get_with"
                        | "http_post_with"
                        | "http_post_stream"
                ) {
                    return;
                }
                let line =
                    url_prefix(&args[1]).and_then(|p| database::line_of(&app.root, &file, p));
                match literal_authority(&args[1]) {
                    Some(Err(m)) => problems.push(WebDiagnostic::web(Some(file.clone()), line, m)),
                    Some(Ok(host)) if !app.http.contains(&host) => {
                        problems.push(WebDiagnostic::web(
                            Some(file.clone()),
                            line,
                            format!(
                                "{host} is not in irq.toml; list every host the app calls: [http] allow = [{host:?}]"
                            ),
                        ));
                    }
                    _ => {}
                }
            });
        }
    }
    problems
}

/// Every `read_secret(s, "NAME")` names a secret listed in `[secrets] names`.
fn check_secrets(app: &WebApp, modules: &[irq_hir::Module]) -> Vec<WebDiagnostic> {
    let mut problems = Vec::new();
    for (index, feature) in app.features.iter().enumerate() {
        for f in &modules[index].functions {
            let file = feature
                .origins
                .get(&f.name)
                .cloned()
                .unwrap_or_else(|| Path::new("app").join(&feature.name));
            irq_hir::visit_expressions(f, &mut |e| {
                if let irq_hir::ExpressionKind::Intrinsic { name, args, .. } = &e.kind
                    && name == "read_secret"
                    && let irq_hir::ExpressionKind::String(secret) = &args[1].kind
                    && !app.secrets.contains(secret)
                {
                    problems.push(WebDiagnostic::web(
                        Some(file.clone()),
                        database::line_of(&app.root, &file, secret),
                        format!(
                            "secret {secret:?} is not in irq.toml; list every secret the app reads: [secrets] names = [{secret:?}]"
                        ),
                    ));
                }
            });
        }
    }
    problems
}

/// `app/shared/` is pure and stands alone; every `model.irq` is pure;
/// `app/root/` is used by no one.
fn check_shared_and_root(features: &[Feature], problems: &mut Vec<WebDiagnostic>) {
    for f in features {
        for u in &f.module.uses {
            if u.module == "root" {
                problems.push(WebDiagnostic::web(
                    Some(Path::new("app").join(&f.name)),
                    Some(u.line),
                    "`root` holds the app's own routes; no feature can use it".into(),
                ));
            }
        }
        // model.irq is pure in every feature: rules are data in, data out.
        if f.name != SHARED {
            let model = Path::new("app").join(&f.name).join("model.irq");
            for function in &f.module.functions {
                if f.origins.get(&function.name) != Some(&model) {
                    continue;
                }
                let capability = function
                    .parameters
                    .iter()
                    .any(|p| irq_ast::is_capability(&p.ty));
                if !function.reads.is_empty() || !function.writes.is_empty() || capability {
                    problems.push(WebDiagnostic::web(
                        Some(model.clone()),
                        Some(function.line),
                        format!(
                            "`fn {}`: model.irq holds pure rules (no capabilities, no effects); move it to service.irq",
                            function.name
                        ),
                    ));
                }
            }
            continue;
        }
        let file = Path::new("app").join(SHARED).join("model.irq");
        for u in &f.module.uses {
            problems.push(WebDiagnostic::web(
                Some(file.clone()),
                Some(u.line),
                format!(
                    "`use {}`: shared code uses no feature (features use shared, not the other way)",
                    u.module
                ),
            ));
        }
        for function in &f.module.functions {
            let capability = function
                .parameters
                .iter()
                .find(|p| irq_ast::is_capability(&p.ty));
            if !function.reads.is_empty() || !function.writes.is_empty() || capability.is_some() {
                problems.push(WebDiagnostic::web(
                    Some(file.clone()),
                    Some(function.line),
                    format!(
                        "`fn {}`: shared code is pure: no capabilities and `reads: none`, `writes: none`",
                        function.name
                    ),
                ));
            }
        }
    }
}

/// Parses and merges one feature's files into a module, and collects its routes.
fn build_feature(
    root: &Path,
    feature: &str,
    dir: &Path,
) -> Result<(Feature, Vec<Route>), Vec<WebDiagnostic>> {
    let mut problems = Vec::new();
    let mut merged = Module {
        name: feature.to_owned(),
        uses: Vec::new(),
        structs: Vec::new(),
        enums: Vec::new(),
        newtypes: Vec::new(),
        functions: Vec::new(),
        tests: Vec::new(),
    };
    let mut origins = BTreeMap::new();
    let parse_file = |relative: &Path, problems: &mut Vec<WebDiagnostic>| -> Option<Module> {
        let source = match read(root, relative) {
            Ok(source) => source,
            Err(e) => {
                problems.push(e);
                return None;
            }
        };
        match irq_parser::parse_unit(&source, feature) {
            Ok(module) => Some(module),
            Err(errors) => {
                problems.extend(errors.into_iter().map(|e| WebDiagnostic {
                    code: e.code,
                    kind: "parse_error",
                    file: Some(relative.into()),
                    line: Some(e.line),
                    span: e.span.map(|s| (s.start, s.end)),
                    message: e.message,
                }));
                None
            }
        }
    };
    let mut add = |module: Module, relative: &Path, merged: &mut Module| {
        for u in module.uses {
            if !merged.uses.iter().any(|x| x.module == u.module) {
                merged.uses.push(u);
            }
        }
        for s in module.structs {
            origins.insert(s.name.clone(), relative.to_owned());
            merged.structs.push(s);
        }
        for e in module.enums {
            origins.insert(e.name.clone(), relative.to_owned());
            merged.enums.push(e);
        }
        for n in module.newtypes {
            origins.insert(n.name.clone(), relative.to_owned());
            merged.newtypes.push(n);
        }
        for f in module.functions {
            origins.insert(f.name.clone(), relative.to_owned());
            merged.functions.push(f);
        }
        for t in module.tests {
            origins.insert(
                irq_ast::test_function_name(merged.tests.len()),
                relative.to_owned(),
            );
            merged.tests.push(t);
        }
    };
    for file in ["model.irq", "service.irq", "errors.irq"] {
        let relative = dir.join(file);
        if !root.join(&relative).exists() {
            continue;
        }
        if let Some(mut module) = parse_file(&relative, &mut problems) {
            for f in &mut module.functions {
                if f.auth.take().is_some() {
                    problems.push(WebDiagnostic::web(
                        Some(relative.clone()),
                        Some(f.line),
                        format!(
                            "`fn {}`: `auth:` belongs on routes (app/<feature>/routes/); this function is reached only through them",
                            f.name
                        ),
                    ));
                }
            }
            let allowed_here = |what: &str| -> Option<String> {
                match (file, what) {
                    ("errors.irq", "struct") | ("errors.irq", "enum") => {
                        Some("errors.irq holds only `pub fn status(error: Error) -> u32`".into())
                    }
                    _ => None,
                }
            };
            if !module.structs.is_empty()
                && let Some(m) = allowed_here("struct")
            {
                problems.push(WebDiagnostic::web(Some(relative.clone()), None, m));
            }
            if !module.enums.is_empty()
                && let Some(m) = allowed_here("enum")
            {
                problems.push(WebDiagnostic::web(Some(relative.clone()), None, m));
            }
            if file == "errors.irq" && module.functions.iter().any(|f| f.name != "status") {
                problems.push(WebDiagnostic::web(
                    Some(relative.clone()),
                    None,
                    "errors.irq holds only `pub fn status(error: Error) -> u32`".into(),
                ));
            }
            add(module, &relative, &mut merged);
        }
    }
    // Routes.
    let routes_dir = dir.join("routes");
    let mut files = Vec::new();
    if root.join(&routes_dir).is_dir()
        && let Err(e) = route_files(root, &routes_dir, &mut files)
    {
        problems.push(e);
    }
    let mut routes = Vec::new();
    for (index, relative) in files.iter().enumerate() {
        let under = relative.strip_prefix(&routes_dir).unwrap_or(relative);
        let mut segments = match segments_of(under) {
            Ok(s) => s,
            Err(m) => {
                problems.push(WebDiagnostic::web(Some(relative.clone()), None, m));
                continue;
            }
        };
        // The URL starts with the feature (`/order-items/...`), except for `root`.
        if feature != "root" {
            segments.insert(0, Ok(feature.replace('_', "-")));
        }
        let Some(mut module) = parse_file(relative, &mut problems) else {
            continue;
        };
        if let Some(t) = module.tests.first() {
            problems.push(WebDiagnostic::web(
                Some(relative.clone()),
                Some(t.line),
                "tests go in model.irq or service.irq, next to what they check; test routes with tests.http.toml".into(),
            ));
        }
        for f in &module.functions {
            if !METHODS.contains(&f.name.as_str()) {
                problems.push(WebDiagnostic::web(
                    Some(relative.clone()),
                    Some(f.line),
                    format!(
                        "`fn {}`: a route file holds only `pub fn get/post/put/patch/delete`; move helpers to service.irq",
                        f.name
                    ),
                ));
            } else if !f.public {
                problems.push(WebDiagnostic::web(
                    Some(relative.clone()),
                    Some(f.line),
                    format!(
                        "`fn {}` answers HTTP requests: write `pub fn {}`",
                        f.name, f.name
                    ),
                ));
            } else if !f.type_params.is_empty() {
                problems.push(WebDiagnostic::web(
                    Some(relative.clone()),
                    Some(f.line),
                    format!(
                        "`fn {}` answers HTTP requests, so its types are fixed: it cannot be generic; call a generic helper from service.irq instead",
                        f.name
                    ),
                ));
            } else if f.auth.is_none() {
                problems.push(WebDiagnostic::web(
                    Some(relative.clone()),
                    Some(f.line),
                    format!(
                        "`fn {}`: every route says who may call it: add `auth: none` (public), `auth: user` or `auth: role(name)` before the other sections",
                        f.name
                    ),
                ));
            }
        }
        for s in &module.structs {
            if !matches!(s.name.as_str(), "Path" | "Query" | "Payload") {
                problems.push(WebDiagnostic::web(
                    Some(relative.clone()),
                    Some(s.line),
                    format!(
                        "`struct {}`: a route file defines only `Path`, `Query` and `Payload`; put other types in model.irq",
                        s.name
                    ),
                ));
            }
        }
        for e in &module.enums {
            problems.push(WebDiagnostic::web(
                Some(relative.clone()),
                Some(e.line),
                format!("`enum {}`: put types in model.irq", e.name),
            ));
        }
        for n in &module.newtypes {
            problems.push(WebDiagnostic::web(
                Some(relative.clone()),
                Some(n.line),
                format!("`type {}`: put types in model.irq", n.name),
            ));
        }
        if module.functions.is_empty() {
            problems.push(WebDiagnostic::web(
                Some(relative.clone()),
                None,
                "a route file needs at least one of `pub fn get/post/put/patch/delete`".into(),
            ));
        }
        let path_struct = module.structs.iter().find(|s| s.name == "Path").cloned();
        let query_struct = module.structs.iter().find(|s| s.name == "Query").cloned();
        let payload_struct = module.structs.iter().find(|s| s.name == "Payload").cloned();
        let has_payload = payload_struct.is_some();
        let path = {
            let mut p = String::new();
            for s in &segments {
                match s {
                    Ok(lit) => {
                        let _ = write!(p, "/{lit}");
                    }
                    Err(param) => {
                        let _ = write!(p, "/:{param}");
                    }
                }
            }
            if p.is_empty() { "/".to_owned() } else { p }
        };
        let params: BTreeSet<&str> = segments
            .iter()
            .filter_map(|s| s.as_ref().err().map(String::as_str))
            .collect();
        // Path struct must name exactly the URL parameters.
        match &path_struct {
            Some(s) => {
                let fields: BTreeSet<&str> = s.fields.iter().map(|f| f.name.as_str()).collect();
                if fields != params {
                    problems.push(WebDiagnostic::web(
                        Some(relative.clone()),
                        Some(s.line),
                        format!(
                            "`struct Path` must have exactly one field per URL parameter: {}",
                            if params.is_empty() {
                                "this URL has none; remove `Path`".to_owned()
                            } else {
                                params.iter().copied().collect::<Vec<_>>().join(", ")
                            }
                        ),
                    ));
                }
                for f in &s.fields {
                    if !matches!(
                        f.ty.as_str(),
                        "str" | "i32" | "i64" | "u32" | "u64" | "dec" | "f64"
                    ) && !names_a_type(&f.ty)
                    {
                        problems.push(WebDiagnostic::web(
                            Some(relative.clone()),
                            Some(s.line),
                            format!(
                                "`Path.{}`: a URL parameter is `str`, an integer type, `dec` or `f64`",
                                f.name
                            ),
                        ));
                    }
                }
            }
            None if !params.is_empty() => problems.push(WebDiagnostic::web(
                Some(relative.clone()),
                None,
                format!(
                    "this URL has parameters ({}); declare `struct Path` with them",
                    params.iter().copied().collect::<Vec<_>>().join(", ")
                ),
            )),
            None => {}
        }
        if let Some(q) = &query_struct {
            for f in &q.fields {
                if !type_is(
                    &f.ty,
                    &["str", "bool", "i32", "i64", "u32", "u64", "dec", "f64"],
                ) && !names_a_type(irq_ast::opt_element(&f.ty).unwrap_or(&f.ty))
                {
                    problems.push(WebDiagnostic::web(
                        Some(relative.clone()),
                        Some(q.line),
                        format!(
                            "`Query.{}`: a query field is str, bool, an integer, dec, f64 or opt of one",
                            f.name
                        ),
                    ));
                }
            }
        }
        for f in module
            .functions
            .iter()
            .filter(|f| METHODS.contains(&f.name.as_str()))
        {
            let mut inputs = Vec::new();
            let order = [
                "path", "query", "payload", "user", "lang", "clock", "env", "secrets", "http",
                "uploads", "mail", "events", "sandbox", "db",
            ];
            let mut last = 0;
            for p in &f.parameters {
                let (expected_ty, input) = match p.name.as_str() {
                    "path" => (
                        "Path",
                        Input::Path(
                            path_struct
                                .as_ref()
                                .map(|s| {
                                    s.fields
                                        .iter()
                                        .map(|x| (x.name.clone(), x.ty.clone()))
                                        .collect()
                                })
                                .unwrap_or_default(),
                        ),
                    ),
                    "query" => (
                        "Query",
                        Input::Query(
                            query_struct
                                .as_ref()
                                .map(|s| {
                                    s.fields
                                        .iter()
                                        .map(|x| (x.name.clone(), x.ty.clone()))
                                        .collect()
                                })
                                .unwrap_or_default(),
                        ),
                    ),
                    "payload" => (
                        "Payload",
                        Input::Payload(
                            payload_struct
                                .as_ref()
                                .map(|s| {
                                    s.fields
                                        .iter()
                                        .map(|x| (x.name.clone(), x.ty.clone()))
                                        .collect()
                                })
                                .unwrap_or_default(),
                        ),
                    ),
                    "clock" => ("Clock", Input::Capability("Clock".into())),
                    "env" => ("Env", Input::Capability("Env".into())),
                    "db" => ("Db", Input::Capability("Db".into())),
                    "secrets" => ("Secrets", Input::Capability("Secrets".into())),
                    "http" => ("Http", Input::Capability("Http".into())),
                    "uploads" => ("Uploads", Input::Capability("Uploads".into())),
                    "mail" => ("Mail", Input::Capability("Mail".into())),
                    "events" => ("Events", Input::Capability("Events".into())),
                    "sandbox" => ("Sandbox", Input::Capability("Sandbox".into())),
                    "user" => ("CurrentUser", Input::Capability("CurrentUser".into())),
                    "lang" => ("i18n.Lang", Input::Lang),
                    other => {
                        problems.push(WebDiagnostic::web(
                            Some(relative.clone()),
                            Some(f.line),
                            format!(
                                "`{}` parameter `{other}`: a route takes `path: Path`, `query: Query`, `payload: Payload`, `user: CurrentUser`, `lang: i18n.Lang`, `clock: Clock`, `env: Env`, `secrets: Secrets`, `http: Http`, `uploads: Uploads`, `mail: Mail`, `events: Events`, `sandbox: Sandbox` and `db: Db`, in that order",
                                f.name
                            ),
                        ));
                        continue;
                    }
                };
                let rank = order.iter().position(|o| *o == p.name).unwrap_or(0);
                if rank < last {
                    problems.push(WebDiagnostic::web(
                        Some(relative.clone()),
                        Some(f.line),
                        format!(
                            "`{}`: parameters go in the order path, query, payload, user, lang, clock, env, secrets, http, uploads, mail, events, sandbox, db",
                            f.name
                        ),
                    ));
                }
                last = rank;
                if p.ty != expected_ty {
                    problems.push(WebDiagnostic::web(
                        Some(relative.clone()),
                        Some(f.line),
                        format!(
                            "`{}` parameter `{}` must have type `{expected_ty}`",
                            f.name, p.name
                        ),
                    ));
                }
                if p.name == "payload" && matches!(f.name.as_str(), "get" | "delete") {
                    problems.push(WebDiagnostic::web(
                        Some(relative.clone()),
                        Some(f.line),
                        format!("`{}` requests have no body", f.name.to_uppercase()),
                    ));
                }
                if p.name == "payload" && !has_payload {
                    problems.push(WebDiagnostic::web(
                        Some(relative.clone()),
                        Some(f.line),
                        "declare `struct Payload` with the request body's fields".into(),
                    ));
                }
                if p.name == "user" && f.auth.as_deref() == Some("none") {
                    problems.push(WebDiagnostic::web(
                        Some(relative.clone()),
                        Some(f.line),
                        format!(
                            "`{}` is public (`auth: none`), so there is no user: use `auth: user` to take `user: CurrentUser`",
                            f.name
                        ),
                    ));
                }
                if p.name == "query" && query_struct.is_none() {
                    problems.push(WebDiagnostic::web(
                        Some(relative.clone()),
                        Some(f.line),
                        "declare `struct Query` with the query parameters".into(),
                    ));
                }
                inputs.push((p.name.clone(), input));
            }
            if !params.is_empty() && !f.parameters.iter().any(|p| p.name == "path") {
                problems.push(WebDiagnostic::web(
                    Some(relative.clone()),
                    Some(f.line),
                    format!(
                        "`{}` must take `path: Path` (this URL has parameters)",
                        f.name
                    ),
                ));
            }
            if f.return_type == "EventStream" && f.name != "get" {
                problems.push(WebDiagnostic::web(
                    Some(relative.clone()),
                    Some(f.line),
                    "an `EventStream` answers a `get`: browsers open it with `new EventSource(url)`".into(),
                ));
            }
            if f.cache.is_some() {
                let problem = if f.name != "get" {
                    Some("`cache:` keeps the answer of a `get`; other methods change things")
                } else if f.auth.as_deref() != Some("none") {
                    Some(
                        "`cache:` is for public pages (`auth: none`): a kept answer is shared by every visitor",
                    )
                } else if f.writes.iter().any(|w| w == "db") {
                    Some("a route with `cache:` cannot write: a kept answer skips the route")
                } else if f.return_type == "EventStream" {
                    Some("an `EventStream` stays open; it cannot be kept with `cache:`")
                } else {
                    None
                };
                if let Some(problem) = problem {
                    problems.push(WebDiagnostic::web(
                        Some(relative.clone()),
                        Some(f.line),
                        problem.into(),
                    ));
                }
            }
            routes.push(Route {
                method: f.name.clone(),
                path: path.clone(),
                segments: segments.clone(),
                feature: feature.to_owned(),
                function: format!("__r{index}_{}", f.name),
                file: relative.clone(),
                line: f.line,
                inputs,
                output: f.return_type.clone(),
                errors: f.errors.clone(),
                writes_db: f.writes.iter().any(|w| w == "db"),
                auth: f.auth.clone().unwrap_or_else(|| "none".into()),
                cache: f.cache,
                newtypes: Vec::new(),
            });
        }
        // `auth:` and `cache:` are the framework's; the language checker does
        // not know them.
        for f in &mut module.functions {
            f.auth = None;
            f.cache = None;
        }
        mangle_route_file(&mut module, index);
        add(module, relative, &mut merged);
    }
    // The feature's error enum and its status function.
    let errors: BTreeSet<String> = routes
        .iter()
        .flat_map(|r| r.errors.iter().cloned())
        .collect();
    if merged.structs.iter().any(|s| s.name == "Error")
        || merged.enums.iter().any(|e| e.name == "Error")
    {
        problems.push(WebDiagnostic::web(
            Some(dir.to_path_buf()),
            None,
            "`Error` is generated from the routes' errors; choose another type name".into(),
        ));
    }
    let status = merged
        .functions
        .iter()
        .find(|f| f.name == "status")
        .cloned();
    if !errors.is_empty() {
        merged.enums.push(EnumDef {
            name: "Error".into(),
            type_params: Vec::new(),
            public: true,
            line: 0,
            variants: errors
                .iter()
                .map(|e| Variant {
                    name: e.clone(),
                    line: 0,
                    fields: None,
                })
                .collect(),
        });
        match &status {
            None => problems.push(WebDiagnostic::web(
                Some(dir.join("errors.irq")),
                None,
                format!(
                    "the routes of `{feature}` can fail with {}; add errors.irq with `pub fn status(error: Error) -> u32` that gives each its HTTP status",
                    errors.iter().cloned().collect::<Vec<_>>().join(", ")
                ),
            )),
            Some(f) => {
                let ok = f.public
                    && f.parameters.len() == 1
                    && f.parameters[0].ty == "Error"
                    && f.return_type == "u32"
                    && f.errors.is_empty();
                if !ok {
                    problems.push(WebDiagnostic::web(
                        Some(dir.join("errors.irq")),
                        Some(f.line),
                        "the status function is written `pub fn status(error: Error) -> u32`".into(),
                    ));
                }
            }
        }
    } else if let Some(f) = &status
        && problems.is_empty()
    {
        problems.push(WebDiagnostic::web(
            Some(dir.join("errors.irq")),
            Some(f.line),
            "no route of this feature declares errors; remove errors.irq".into(),
        ));
    }
    if problems.is_empty() {
        Ok((
            Feature {
                name: feature.to_owned(),
                module: merged,
                origins,
                has_status: !errors.is_empty(),
            },
            routes,
        ))
    } else {
        Err(problems)
    }
}

/// Type-checks every feature against the others' interfaces, reporting errors in
/// the file each item came from, with written names.
fn check_features(features: &[Feature], problems: &mut Vec<WebDiagnostic>) {
    let interfaces: Vec<irq_ast::Interface> = features
        .iter()
        .map(|f| irq_ast::interface(&f.module))
        .collect();
    // Cycles between features.
    let uses: BTreeMap<&str, Vec<&str>> = features
        .iter()
        .map(|f| {
            (
                f.name.as_str(),
                f.module.uses.iter().map(|u| u.module.as_str()).collect(),
            )
        })
        .collect();
    for f in features {
        let mut stack = vec![(f.name.as_str(), vec![f.name.as_str()])];
        while let Some((at, trail)) = stack.pop() {
            for next in uses.get(at).into_iter().flatten() {
                if *next == f.name {
                    problems.push(WebDiagnostic::web(
                        Some(Path::new("app").join(&f.name)),
                        None,
                        format!(
                            "features use each other in a cycle: {} -> {}",
                            trail.join(" -> "),
                            f.name
                        ),
                    ));
                    return;
                }
                if !trail.contains(next) {
                    let mut t = trail.clone();
                    t.push(next);
                    stack.push((next, t));
                }
            }
        }
    }
    for (index, f) in features.iter().enumerate() {
        let imports: Vec<irq_ast::Interface> = interfaces
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != index)
            .map(|(_, iface)| iface.clone())
            .collect();
        if let Err(errors) = irq_check::check_with(&f.module, &imports) {
            for e in errors {
                problems.push(WebDiagnostic {
                    code: e.code,
                    kind: "type_error",
                    file: Some(
                        f.origins
                            .get(&e.function)
                            .or_else(|| {
                                // A test is named as written: `test "..."`.
                                let index = f
                                    .module
                                    .tests
                                    .iter()
                                    .position(|t| format!("test {:?}", t.name) == e.function)?;
                                f.origins.get(&irq_ast::test_function_name(index))
                            })
                            .cloned()
                            .unwrap_or_else(|| Path::new("app").join(&f.name))
                            .into(),
                    ),
                    line: e.line,
                    span: e.span,
                    message: unmangle(&e.message),
                });
            }
        }
    }
}

/// Lowers every feature to HIR (after `load` succeeded).
pub fn lower(app: &WebApp) -> Result<Vec<irq_hir::Module>, String> {
    let interfaces: Vec<irq_ast::Interface> = app
        .features
        .iter()
        .map(|f| irq_ast::interface(&f.module))
        .collect();
    app.features
        .iter()
        .enumerate()
        .map(|(index, f)| {
            let imports: Vec<irq_ast::Interface> = interfaces
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != index)
                .map(|(_, iface)| iface.clone())
                .collect();
            irq_hir::lower_with(&f.module, &imports).map_err(|e| e.to_string())
        })
        .collect()
}

/// One IRQ test of an app: which feature module runs it, and where it is written.
#[derive(Debug, Clone)]
pub struct AppTest {
    pub feature: usize,
    pub name: String,
    pub function: String,
    pub file: PathBuf,
    pub line: usize,
    /// `db: fresh`: run with `testing::run_db_test`.
    pub fresh_db: bool,
}

/// Lowers every feature with its tests as functions, for `irq web test`.
pub fn lower_with_tests(app: &WebApp) -> Result<(Vec<irq_hir::Module>, Vec<AppTest>), String> {
    let interfaces: Vec<irq_ast::Interface> = app
        .features
        .iter()
        .map(|f| irq_ast::interface(&f.module))
        .collect();
    let mut modules = Vec::new();
    let mut tests = Vec::new();
    for (index, f) in app.features.iter().enumerate() {
        let imports: Vec<irq_ast::Interface> = interfaces
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != index)
            .map(|(_, iface)| iface.clone())
            .collect();
        let (module, names) =
            irq_hir::lower_with_tests(&f.module, &imports).map_err(|e| e.to_string())?;
        for ((name, function), test) in names.into_iter().zip(&f.module.tests) {
            tests.push(AppTest {
                feature: index,
                file: f
                    .origins
                    .get(&function)
                    .cloned()
                    .unwrap_or_else(|| Path::new("app").join(&f.name)),
                name,
                function,
                line: test.line,
                fresh_db: test.fresh_db,
            });
        }
        modules.push(module);
    }
    Ok((modules, tests))
}

/// Whether the app needs irq-web's native runtime (SQLite, Argon2, sessions):
/// a database, a password or session built-in, or a route that is not public.
/// Such an app is built with cargo.
pub fn needs_native(app: &WebApp, modules: &[irq_hir::Module]) -> bool {
    irq_codegen_rust::needs_database(modules)
        || !app.migrations.is_empty()
        || app.postgres.is_some()
        || app.routes.iter().any(|r| r.auth != "none")
}

/// The route table as JSON (`irq web routes`).
pub fn routes_json(app: &WebApp) -> String {
    let rows: Vec<String> = app
        .routes
        .iter()
        .map(|r| {
            let inputs: Vec<String> = r
                .inputs
                .iter()
                .map(|(name, input)| {
                    let detail = match input {
                        Input::Path(fields) | Input::Query(fields) => fields
                            .iter()
                            .map(|(n, t)| format!("{n}: {t}"))
                            .collect::<Vec<_>>()
                            .join(", "),
                        Input::Payload(_) => "Payload".into(),
                        Input::Capability(c) => c.clone(),
                        Input::Lang => "i18n.Lang".into(),
                    };
                    format!("{name:?}:{detail:?}")
                })
                .collect();
            format!(
                "{{\"method\":{:?},\"path\":{:?},\"feature\":{:?},\"file\":{:?},\"line\":{},\"inputs\":{{{}}},\"output\":{:?},\"errors\":[{}]}}",
                r.method.to_uppercase(),
                r.path,
                r.feature,
                r.file.to_string_lossy().replace('\\', "/"),
                r.line,
                inputs.join(","),
                unmangle(&r.output),
                r.errors.iter().map(|e| format!("{e:?}")).collect::<Vec<_>>().join(",")
            )
        })
        .collect();
    format!(
        "{{\"status\":\"ok\",\"kind\":\"web_routes\",\"app\":{:?},\"routes\":[{}]}}",
        app.name,
        rows.join(",")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mail_and_jobs_settings_are_checked() {
        let parsed = parse_manifest(
            "[package]\nname = \"a\"\n[mail]\nfrom = \"Shop <noreply@shop.example>\"\nsmtp = \"smtp.shop.example:465\"\nuser_secret = \"SMTP_USER\"\npassword_secret = \"SMTP_PASSWORD\"\n[jobs.cleanup]\nrun = \"photos.cleanup\"\nevery = \"2h\"\n",
        )
        .unwrap();
        assert_eq!(
            parsed.mail.from.as_deref(),
            Some("Shop <noreply@shop.example>")
        );
        assert_eq!(parsed.mail.smtp.as_deref(), Some("smtp.shop.example:465"));
        assert_eq!(
            parsed.jobs,
            vec![Job {
                name: "cleanup".into(),
                feature: "photos".into(),
                function: "cleanup".into(),
                every_seconds: 7200,
            }]
        );
        for bad in [
            "[mail]\nfrom = \"not an address\"",
            "[mail]\nfrom = \"a@b.c\\r\\nBcc: x@y.z\"",
            "[mail]\nfrom = \"a@b.c\"\nsmtp = \"smtp.example.com\"",
            "[mail]\nsmtp = \"smtp.example.com:465\"",
            "[mail]\nfrom = \"a@b.c\"\nuser_secret = \"SMTP_USER\"",
            "[mail]\nfrom = \"a@b.c\"\npassword_secret = \"hunter2\"",
            "[jobs.x]\nrun = \"photos.cleanup\"",
            "[jobs.x]\nrun = \"photos.cleanup\"\nevery = \"5s\"",
            "[jobs.x]\nrun = \"photos.cleanup\"\nevery = \"10 minutes\"",
            "[jobs.x]\nrun = \"cleanup\"\nevery = \"1h\"",
            "[jobs.Bad]\nrun = \"a.b\"\nevery = \"1h\"",
        ] {
            assert!(
                parse_manifest(&format!("[package]\nname = \"a\"\n{bad}\n")).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn uploads_settings_are_checked() {
        let parsed = parse_manifest(
            "[package]\nname = \"a\"\n[uploads]\ndir = \"files\"\nmax_bytes = 2048\ntypes = [\"image/png\", \"application/pdf\"]\n",
        )
        .unwrap();
        assert_eq!(
            parsed.uploads,
            UploadSettings {
                dir: "files".into(),
                max_bytes: 2048,
                types: vec!["image/png".into(), "application/pdf".into()],
            }
        );
        for bad in [
            "types = [\"text/html\"]",
            "types = [\"image/svg+xml\"]",
            "max_bytes = 0",
            "dir = \"\"",
            "folder = \"x\"",
        ] {
            assert!(
                parse_manifest(&format!("[package]\nname = \"a\"\n[uploads]\n{bad}\n")).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn manifest_is_strict() {
        let m = |name: &str, port, database: Option<&str>| Manifest {
            name: name.into(),
            port,
            database: database.map(str::to_owned),
            secrets: Vec::new(),
            web: WebSettings::default(),
            http: Vec::new(),
            postgres: None,
            uploads: UploadSettings::default(),
            mail: MailSettings {
                outbox: "data/outbox".into(),
                ..MailSettings::default()
            },
            jobs: Vec::new(),
            languages: Vec::new(),
        };
        assert_eq!(
            parse_manifest("[package]\nname = \"shop\"\n"),
            Ok(m("shop", 8080, None))
        );
        assert_eq!(
            parse_manifest("[package]\nname = \"shop\"\n[web]\nport = 9000\n"),
            Ok(m("shop", 9000, None))
        );
        assert_eq!(
            parse_manifest("[package]\nname = \"shop\"\n[database]\npath = \"data/shop.db\"\n"),
            Ok(m("shop", 8080, Some("data/shop.db")))
        );
        assert!(parse_manifest("[package]\nname = \"shop\"\nsources = []\n").is_err());
        assert!(parse_manifest("[web]\nport = 1\n").is_err());
        assert!(parse_manifest("[package]\nname = \"a\"\n[web]\nport = 70000\n").is_err());
        let web = parse_manifest(
            "[package]\nname = \"a\"\n[web]\nmax_body_bytes = 4096\ntimeout_ms = 2000\ncors = [\"https://app.example\", \"http://localhost:5173\"]\n",
        )
        .unwrap()
        .web;
        assert_eq!(
            web,
            WebSettings {
                max_body_bytes: 4096,
                timeout_ms: 2000,
                max_connections: 256,
                cors: vec!["https://app.example".into(), "http://localhost:5173".into()],
                public_writes_per_minute: 20,
                behind_proxy: false,
                wasm: false,
                ..WebSettings::default()
            }
        );
        let web = parse_manifest(
            "[package]\nname = \"a\"\n[web]\npublic_writes_per_minute = 5\nbehind_proxy = true\n",
        )
        .unwrap()
        .web;
        assert_eq!((web.public_writes_per_minute, web.behind_proxy), (5, true));
        let pg = parse_manifest(
            "[package]\nname = \"a\"\n[database]\nengine = \"postgres\"\nurl_secret = \"DATABASE_URL\"\n",
        )
        .unwrap();
        assert_eq!(pg.postgres.as_deref(), Some("DATABASE_URL"));
        for bad in [
            "[database]\nengine = \"postgres\"\n",
            "[database]\nengine = \"postgres\"\nurl_secret = \"postgres://u:p@h/db\"\n",
            "[database]\nengine = \"postgres\"\nurl_secret = \"DATABASE_URL\"\npath = \"x.db\"\n",
            "[database]\nurl_secret = \"DATABASE_URL\"\n",
            "[database]\nengine = \"mysql\"\n",
        ] {
            assert!(
                parse_manifest(&format!("[package]\nname = \"a\"\n{bad}")).is_err(),
                "{bad}"
            );
        }
        for bad in [
            "max_body_bytes = 0",
            "timeout_ms = 5",
            "max_connections = 100000",
            "public_writes_per_minute = 0",
            "behind_proxy = yes",
            "cors = [\"*\"]",
            "cors = [\"https://app.example/path\"]",
            "cors = [\"app.example\"]",
        ] {
            assert!(
                parse_manifest(&format!("[package]\nname = \"a\"\n[web]\n{bad}\n")).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn route_file_paths_become_urls() {
        let seg = |p: &str| segments_of(Path::new(p));
        assert_eq!(seg("index.irq"), Ok(vec![]));
        assert_eq!(seg("[id].irq"), Ok(vec![Err("id".into())]));
        assert_eq!(
            seg("[id]/cancel.irq"),
            Ok(vec![Err("id".into()), Ok("cancel".into())])
        );
        assert_eq!(seg("bulk-update.irq"), Ok(vec![Ok("bulk-update".into())]));
        assert!(seg("BulkUpdate.irq").is_err());
        assert!(seg("[orderId].irq").is_err());
    }

    #[test]
    fn internal_names_are_hidden_in_messages() {
        assert_eq!(
            unmangle("function `__r3_post` returns `__r12_Payload`; __rx stays"),
            "function `post` returns `Payload`; __rx stays"
        );
    }
}

#[cfg(test)]
mod dialect_tests {
    use crate::db_runtime::{__rt_pg_dialect, __rt_pg_placeholders};

    #[test]
    fn placeholders_become_numbered_outside_quotes() {
        assert_eq!(
            __rt_pg_placeholders("SELECT id FROM t WHERE a = ? AND b = '?' AND c = ?"),
            "SELECT id FROM t WHERE a = $1 AND b = '?' AND c = $2"
        );
    }

    #[test]
    fn migrations_are_translated_for_postgres() {
        assert_eq!(
            __rt_pg_dialect(
                "CREATE TABLE t (id INTEGER PRIMARY KEY, n integer NOT NULL DEFAULT 0, s TEXT DEFAULT 'INTEGER');"
            ),
            "CREATE TABLE t (id BIGINT GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY, n BIGINT NOT NULL DEFAULT 0, s TEXT DEFAULT 'INTEGER');"
        );
    }

    #[test]
    fn the_client_is_the_proxy_s_last_forwarded_address_only_behind_a_local_proxy() {
        use crate::http_runtime::__rt_client;
        let local: std::net::IpAddr = "127.0.0.1".parse().unwrap();
        let remote: std::net::IpAddr = "192.0.2.7".parse().unwrap();
        let forwarded = Some("203.0.113.9, 198.51.100.1");
        assert_eq!(__rt_client(Some(local), forwarded, true), "198.51.100.1");
        // Without the setting, or from another machine, the header is ignored.
        assert_eq!(__rt_client(Some(local), forwarded, false), "127.0.0.1");
        assert_eq!(__rt_client(Some(remote), forwarded, true), "192.0.2.7");
        // A header that is not an address is ignored.
        assert_eq!(__rt_client(Some(local), Some("unknown"), true), "127.0.0.1");
        assert_eq!(__rt_client(Some(local), None, true), "127.0.0.1");
    }
}

#[cfg(test)]
mod image_tests {
    use crate::db_runtime::__rt_image_resize;

    fn encoded(width: u32, height: u32, format: image::ImageFormat) -> Vec<u8> {
        let picture = image::RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])
        });
        let mut out = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    fn size(bytes: &[u8]) -> (u32, u32) {
        let picture = image::load_from_memory(bytes).unwrap();
        (picture.width(), picture.height())
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &b in bytes {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }

    #[test]
    fn thumbnails_keep_the_shape_and_never_grow() {
        let png = encoded(800, 200, image::ImageFormat::Png);
        let small = __rt_image_resize(&png, "png", 320).unwrap();
        assert_eq!(&small[1..4], b"PNG");
        assert_eq!(size(&small), (320, 80));
        let jpeg = encoded(600, 900, image::ImageFormat::Jpeg);
        let small = __rt_image_resize(&jpeg, "jpg", 300).unwrap();
        assert_eq!(&small[..2], &[0xFF, 0xD8]);
        assert_eq!(size(&small), (300, 450));
        // Narrower than asked: the same size; and the width is kept within 1..2048.
        assert_eq!(
            size(&__rt_image_resize(&png, "png", 1000).unwrap()),
            (800, 200)
        );
        assert_eq!(size(&__rt_image_resize(&png, "png", 0).unwrap()), (1, 1));
    }

    #[test]
    fn what_is_not_a_small_enough_png_or_jpeg_is_refused() {
        let png = encoded(4, 4, image::ImageFormat::Png);
        assert!(__rt_image_resize(&png, "gif", 2).is_none());
        assert!(__rt_image_resize(b"not an image", "png", 2).is_none());
        assert!(__rt_image_resize(&png[..png.len() / 2], "png", 2).is_none());
        // A header that claims 100000 x 100000 pixels is refused before decoding.
        let mut huge = png.clone();
        huge[16..20].copy_from_slice(&100_000u32.to_be_bytes());
        huge[20..24].copy_from_slice(&100_000u32.to_be_bytes());
        let crc = crc32(&huge[12..29]);
        huge[29..33].copy_from_slice(&crc.to_be_bytes());
        assert!(__rt_image_resize(&huge, "png", 2).is_none());
    }
}

#[cfg(test)]
mod json_pointer_tests {
    use crate::db_runtime::__rt_json_pointer as at;

    #[test]
    fn reads_the_string_a_pointer_names() {
        let doc = r#"{"a": [1, {"x": [true, null]}, {"b": "hi \"you\" \u0627\ud83d\ude00"}], "c~/d": "k"}"#;
        assert_eq!(at(doc, "/a/2/b").as_deref(), Some("hi \"you\" ا😀"));
        assert_eq!(at(doc, "/c~0~1d").as_deref(), Some("k"));
        assert_eq!(
            at(
                r#"{"choices":[{"delta":{"content":""}}]}"#,
                "/choices/0/delta/content"
            )
            .as_deref(),
            Some("")
        );
    }

    #[test]
    fn anything_else_is_none() {
        let doc = r#"{"a": [1, 2], "n": 5, "o": {}}"#;
        for pointer in [
            "/a/5", "/a/0", "/n", "/o", "/o/x", "/missing", "", "a", "/a/x",
        ] {
            assert_eq!(at(doc, pointer), None, "{pointer}");
        }
        for broken in [
            "",
            "{",
            r#"{"a": "#,
            r#"{"a": "x"#,
            "[[[[",
            r#"{"a" 1}"#,
            "nul",
        ] {
            assert_eq!(at(broken, "/a"), None, "{broken}");
        }
        let deep = format!("{}\"x\"{}", "[".repeat(200), "]".repeat(200));
        assert_eq!(at(&deep, &"/0".repeat(200)), None);
    }
}
