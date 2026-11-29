// ---------------------------------------------------------------- database runtime
//
// SQLite through rusqlite, used twice like http_runtime.rs:
// - `irq web build` pastes this text into the generated server;
// - `irq web dev` and `irq web test` compile it as a module of irq-web.
// So every way of running an app executes SQL through the same code. It must stay
// plain Rust (editions 2021 and 2024), without `use` lines.
//
// Each request that takes `db: Db` gets its own connection on its thread, inside
// one transaction: `__rt_db_begin` before the route, `__rt_db_end(commit)` after.

/// A value in a column or a `?` parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IrqDbValue {
    Null,
    Int(i64),
    Text(String),
}

/// What a statement produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum __RtDbOut {
    Rows(Vec<String>, Vec<Vec<IrqDbValue>>),
    Changed(u64),
    Inserted(i64),
}

/// The database file every request opens (set once at start, or per test file).
static __RT_DB_PATH: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub(crate) fn __rt_db_set_path(path: &str) {
    *__RT_DB_PATH.lock().unwrap_or_else(|e| e.into_inner()) = path.to_string();
}

thread_local! {
    static __RT_DB: std::cell::RefCell<Option<rusqlite::Connection>> = const { std::cell::RefCell::new(None) };
}

fn __rt_db_connect(path: &str) -> Result<rusqlite::Connection, String> {
    let conn = rusqlite::Connection::open(path).map_err(|e| e.to_string())?;
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")
        .map_err(|e| e.to_string())?;
    Ok(conn)
}

/// Opens this thread's connection and starts the request's transaction.
/// A request that writes takes the write lock at once (`BEGIN IMMEDIATE`), so
/// it never fails half way because another request wrote first.
pub(crate) fn __rt_db_begin(write: bool) -> Result<(), String> {
    let path = __RT_DB_PATH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let conn = __rt_db_connect(&path)?;
    conn.execute_batch(if write { "BEGIN IMMEDIATE" } else { "BEGIN" })
        .map_err(|e| e.to_string())?;
    __RT_DB.with(|db| *db.borrow_mut() = Some(conn));
    Ok(())
}

/// Ends the request's transaction: commit after `ok`, roll back after `err`
/// or a trap. Returns false when the commit itself failed (then nothing was
/// saved).
pub(crate) fn __rt_db_end(commit: bool) -> bool {
    let conn = __RT_DB.with(|db| db.borrow_mut().take());
    match conn {
        None => true,
        Some(conn) => {
            if commit {
                if conn.execute_batch("COMMIT").is_ok() {
                    return true;
                }
                let _ = conn.execute_batch("ROLLBACK");
                false
            } else {
                let _ = conn.execute_batch("ROLLBACK");
                true
            }
        }
    }
}

fn __rt_db_bind(value: &IrqDbValue) -> rusqlite::types::Value {
    match value {
        IrqDbValue::Null => rusqlite::types::Value::Null,
        IrqDbValue::Int(n) => rusqlite::types::Value::Integer(*n),
        IrqDbValue::Text(s) => rusqlite::types::Value::Text(s.clone()),
    }
}

/// Runs one statement on this thread's connection. `op` is the IRQ built-in:
/// `query`, `query_one` and `query_opt` read rows (and must not change data),
/// `execute` returns the rows changed, `insert` the new row's id.
pub(crate) fn __rt_db_run(op: &str, sql: &str, params: &[IrqDbValue]) -> Result<__RtDbOut, String> {
    __RT_DB.with(|db| {
        let db = db.borrow();
        let conn = db
            .as_ref()
            .ok_or_else(|| "no database connection for this request".to_string())?;
        let mut stmt = conn.prepare_cached(sql).map_err(|e| e.to_string())?;
        let bound: Vec<rusqlite::types::Value> = params.iter().map(__rt_db_bind).collect();
        let reads = op == "query" || op == "query_one" || op == "query_opt";
        if reads != stmt.readonly() {
            return Err(if reads {
                format!("`{op}` only reads; use `execute` or `insert` to change data")
            } else {
                format!("`{op}` changes data; use `query` to read")
            });
        }
        if reads {
            let columns: Vec<String> = stmt.column_names().iter().map(|c| c.to_string()).collect();
            let count = columns.len();
            let mut rows = stmt
                .query(rusqlite::params_from_iter(bound.iter()))
                .map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            while let Some(row) = rows.next().map_err(|e| e.to_string())? {
                let mut values = Vec::with_capacity(count);
                for i in 0..count {
                    values.push(match row.get_ref(i).map_err(|e| e.to_string())? {
                        rusqlite::types::ValueRef::Null => IrqDbValue::Null,
                        rusqlite::types::ValueRef::Integer(n) => IrqDbValue::Int(n),
                        rusqlite::types::ValueRef::Text(t) => IrqDbValue::Text(
                            String::from_utf8(t.to_vec()).map_err(|e| e.to_string())?,
                        ),
                        rusqlite::types::ValueRef::Real(_) | rusqlite::types::ValueRef::Blob(_) => {
                            return Err(format!(
                                "column `{}` holds a real or a blob, which IRQ cannot read",
                                columns[i]
                            ));
                        }
                    });
                }
                out.push(values);
                if op != "query" {
                    break;
                }
            }
            Ok(__RtDbOut::Rows(columns, out))
        } else {
            let changed = stmt
                .execute(rusqlite::params_from_iter(bound.iter()))
                .map_err(|e| e.to_string())?;
            if op == "insert" {
                Ok(__RtDbOut::Inserted(conn.last_insert_rowid()))
            } else {
                Ok(__RtDbOut::Changed(changed as u64))
            }
        }
    })
}

/// Applies the migrations not applied yet, in order, each in its own
/// transaction, and records them in `irq_migrations`. A migration that changed
/// after it was applied is an error: write a new one instead.
pub(crate) fn __rt_db_migrate(path: &str, migrations: &[(&str, &str)]) -> Result<usize, String> {
    let conn = __rt_db_connect(path)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL; CREATE TABLE IF NOT EXISTS irq_migrations (name TEXT PRIMARY KEY, sql TEXT NOT NULL); CREATE TABLE IF NOT EXISTS irq_sessions (token_hash TEXT PRIMARY KEY, user_id INTEGER NOT NULL, roles TEXT NOT NULL, expires_ms INTEGER NOT NULL);",
    )
    .map_err(|e| e.to_string())?;
    let mut applied = 0;
    for (name, sql) in migrations {
        let done: Option<String> = conn
            .query_row(
                "SELECT sql FROM irq_migrations WHERE name = ?1",
                [name],
                |row| row.get(0),
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other.to_string()),
            })?;
        match done {
            Some(old) if old == *sql => continue,
            Some(_) => {
                return Err(format!(
                    "migration {name} changed after it was applied; add a new migration instead"
                ));
            }
            None => {}
        }
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        tx.execute_batch(sql)
            .map_err(|e| format!("migration {name}: {e}"))?;
        tx.execute(
            "INSERT INTO irq_migrations (name, sql) VALUES (?1, ?2)",
            [name, sql],
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        applied += 1;
    }
    Ok(applied)
}

// ---------------------------------------------------------------- passwords and sessions
//
// A session is a random token the client sends as `Authorization: Bearer <token>`.
// The database keeps only its SHA-256, so a copy of the database does not hold
// usable tokens. Passwords are stored as Argon2id hashes (PHC strings).

/// How long a session lasts: 30 days.
const __SESSION_MS: i64 = 30 * 24 * 60 * 60 * 1000;

fn __rt_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn __rt_sha256_hex(text: &str) -> String {
    let digest = <sha2::Sha256 as sha2::Digest>::digest(text.as_bytes());
    digest.iter().map(|b| format!("{:02x}", b)).collect()
}

/// An Argon2id hash of `password`, with a random salt.
pub(crate) fn __rt_hash_password(password: &str) -> Result<String, String> {
    let argon = argon2::Argon2::default();
    <argon2::Argon2 as argon2::password_hash::PasswordHasher<
        argon2::password_hash::phc::PasswordHash,
    >>::hash_password(&argon, password.as_bytes())
    .map(|h| h.to_string())
    .map_err(|e| e.to_string())
}

/// Whether `password` matches `hash` (false for a malformed hash).
pub(crate) fn __rt_verify_password(password: &str, hash: &str) -> bool {
    let argon = argon2::Argon2::default();
    <argon2::Argon2 as argon2::password_hash::PasswordVerifier<str>>::verify_password(
        &argon,
        password.as_bytes(),
        hash,
    )
    .is_ok()
}

/// Starts a session for `user_id` in the request's transaction (so it exists
/// only if the request succeeds) and returns its token.
pub(crate) fn __rt_start_session(user_id: i64, roles: &[String]) -> Result<String, String> {
    if let Some(bad) = roles.iter().find(|r| {
        r.is_empty()
            || !r
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    }) {
        return Err(format!(
            "role {:?}: a role is lowercase letters, digits and `_`",
            bad
        ));
    }
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    let token: String = bytes.iter().map(|b| format!("{:02x}", b)).collect();
    __RT_DB.with(|db| {
        let db = db.borrow();
        let conn = db
            .as_ref()
            .ok_or_else(|| "no database connection for this request".to_string())?;
        conn.execute(
            "INSERT INTO irq_sessions (token_hash, user_id, roles, expires_ms) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![__rt_sha256_hex(&token), user_id, roles.join(","), __rt_now() + __SESSION_MS],
        )
        .map_err(|e| e.to_string())?;
        Ok(token)
    })
}

/// Ends the session the request came with (`session` is its token hash).
pub(crate) fn __rt_end_session(session: &str) -> Result<(), String> {
    __RT_DB.with(|db| {
        let db = db.borrow();
        let conn = db
            .as_ref()
            .ok_or_else(|| "no database connection for this request".to_string())?;
        conn.execute("DELETE FROM irq_sessions WHERE token_hash = ?1", [session])
            .map_err(|e| e.to_string())?;
        Ok(())
    })
}

/// Who a bearer token belongs to: (user id, roles, token hash), if the session
/// exists and has not expired. Uses its own short connection.
pub(crate) fn __rt_auth_lookup(token: &str) -> Result<Option<(i64, Vec<String>, String)>, String> {
    if token.len() != 64 || !token.chars().all(|c| c.is_ascii_hexdigit()) {
        return Ok(None);
    }
    let path = __RT_DB_PATH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let conn = __rt_db_connect(&path)?;
    let hash = __rt_sha256_hex(token);
    let found = conn.query_row(
        "SELECT user_id, roles FROM irq_sessions WHERE token_hash = ?1 AND expires_ms > ?2",
        rusqlite::params![hash, __rt_now()],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
    );
    match found {
        Ok((id, roles)) => Ok(Some((
            id,
            roles
                .split(',')
                .filter(|r| !r.is_empty())
                .map(|r| r.to_string())
                .collect(),
            hash,
        ))),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Who may call a route with `auth` (`none`, `user` or `role(name)`), given the
/// request's bearer token. `Ok(None)` for a public route; `Ok(Some(user))` for a
/// valid session; `Err(401)` without a valid session, `Err(403)` without the
/// role, `Err(500)` when the session store fails.
pub(crate) fn __rt_authorize(
    auth: &str,
    bearer: Option<&str>,
) -> Result<Option<(i64, Vec<String>, String)>, u16> {
    if auth == "none" {
        return Ok(None);
    }
    let token = bearer.ok_or(401u16)?;
    let user = match __rt_auth_lookup(token) {
        Ok(Some(user)) => user,
        Ok(None) => return Err(401),
        Err(e) => {
            eprintln!("{{\"level\":\"error\",\"session_error\":{:?}}}", e);
            return Err(500);
        }
    };
    if let Some(role) = auth.strip_prefix("role(").and_then(|r| r.strip_suffix(')')) {
        if !user.1.iter().any(|r| r == role) {
            return Err(403);
        }
    }
    Ok(Some(user))
}

// ---------------------------------------------------------------- outgoing HTTP
//
// `http_get` and `http_post` reach only the hosts irq.toml lists in
// `[http] allow`, exactly. This is what keeps a URL built from user input from
// reaching an internal address (SSRF). HTTPS only; plain HTTP is accepted for
// localhost, for local tests. Redirects are not followed (a redirect could leave
// the allowed hosts), replies are limited to 1 MiB, and a request times out
// after 10 seconds. Any status other than 2xx is an error.

static __RT_HTTP_ALLOW: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn __rt_http_set_allow(hosts: &[String]) {
    *__RT_HTTP_ALLOW.lock().unwrap_or_else(|e| e.into_inner()) = hosts.to_vec();
}

/// The authority (`host` or `host:port`, lower case) of an allowed-scheme URL.
pub(crate) fn __rt_url_authority(url: &str) -> Result<String, String> {
    let (rest, https) = if let Some(rest) = url.strip_prefix("https://") {
        (rest, true)
    } else if let Some(rest) = url.strip_prefix("http://") {
        (rest, false)
    } else {
        return Err("a URL starts with https://".to_string());
    };
    let end = rest
        .find(|c| c == '/' || c == '?' || c == '#')
        .unwrap_or(rest.len());
    let authority = rest[..end].to_ascii_lowercase();
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return Err("the URL has no plain host".to_string());
    }
    let host = match authority.rsplit_once(':') {
        Some((host, port)) if port.chars().all(|c| c.is_ascii_digit()) => host,
        _ => authority.as_str(),
    };
    if !https && !(host == "localhost" || host == "127.0.0.1" || host == "[::1]") {
        return Err("plain http:// is only for localhost; use https://".to_string());
    }
    Ok(authority)
}

/// One request to an allowed host; the reply's body, or why it failed.
pub(crate) fn __rt_http(method: &str, url: &str, body: Option<&str>) -> Result<String, String> {
    let authority = __rt_url_authority(url)?;
    let allowed = __RT_HTTP_ALLOW
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .any(|a| *a == authority);
    if !allowed {
        return Err(format!(
            "{authority} is not in irq.toml [http] allow; requests go only to listed hosts"
        ));
    }
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(10)))
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .build()
        .new_agent();
    let reply = match body {
        None => agent.get(url).call(),
        Some(json) => agent
            .post(url)
            .header("Content-Type", "application/json")
            .send(json),
    };
    // The log gets the host and a kind of failure, never the URL (it may carry
    // a secret in its query).
    let failed = |e: &ureq::Error| {
        let kind = match e {
            ureq::Error::Timeout(_) => "timed out",
            ureq::Error::HostNotFound => "host not found",
            ureq::Error::ConnectionFailed => "connection failed",
            ureq::Error::BodyExceedsLimit(_) => "reply larger than 1 MiB",
            ureq::Error::Io(_) => "network error",
            _ => "request failed",
        };
        format!("{method} {authority}: {kind}")
    };
    let mut reply = reply.map_err(|e| failed(&e))?;
    let status = reply.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("{method} {authority}: status {status}"));
    }
    reply
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_string()
        .map_err(|e| failed(&e))
}
