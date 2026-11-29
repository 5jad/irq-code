// ---------------------------------------------------------------- database runtime
//
// SQLite (rusqlite) or PostgreSQL (postgres + rustls), used twice like
// http_runtime.rs:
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

/// Where requests connect: an SQLite file, or a PostgreSQL URL (set once at
/// start, or per test file).
static __RT_DB_PATH: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
static __RT_DB_POSTGRES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Idle PostgreSQL connections: opening one per request would cost a round trip.
#[cfg(feature = "postgres")]
static __RT_PG_POOL: std::sync::Mutex<Vec<postgres::Client>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn __rt_db_set_path(path: &str) {
    *__RT_DB_PATH.lock().unwrap_or_else(|e| e.into_inner()) = path.to_string();
    __RT_DB_POSTGRES.store(false, std::sync::atomic::Ordering::SeqCst);
}

pub(crate) fn __rt_db_set_postgres(url: &str) {
    *__RT_DB_PATH.lock().unwrap_or_else(|e| e.into_inner()) = url.to_string();
    __RT_DB_POSTGRES.store(true, std::sync::atomic::Ordering::SeqCst);
    #[cfg(feature = "postgres")]
    __RT_PG_POOL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

/// A connection to either engine.
pub(crate) enum __RtConn {
    Sqlite(rusqlite::Connection),
    #[cfg(feature = "postgres")]
    Postgres(postgres::Client),
}

thread_local! {
    static __RT_DB: std::cell::RefCell<Option<__RtConn>> = const { std::cell::RefCell::new(None) };
}

fn __rt_db_connect(path: &str) -> Result<rusqlite::Connection, String> {
    let conn = rusqlite::Connection::open(path).map_err(|e| e.to_string())?;
    conn.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|e| e.to_string())?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")
        .map_err(|e| e.to_string())?;
    Ok(conn)
}

#[cfg(feature = "postgres")]
fn __rt_pg_connect(url: &str) -> Result<postgres::Client, String> {
    // TLS when the server offers it (sslmode=prefer by default; require it with
    // `sslmode=require` in the URL), checked against the Mozilla roots.
    let tls = tokio_postgres_rustls::MakeRustlsConnect::with_webpki_roots();
    // The error text may repeat the URL (and its password): keep it out.
    postgres::Client::connect(url, tls).map_err(|e| match e.as_db_error() {
        Some(db) => format!("PostgreSQL: {}", db.message()),
        None => "cannot connect to PostgreSQL".to_string(),
    })
}

/// A connection for the configured database (from the pool for PostgreSQL).
fn __rt_open() -> Result<__RtConn, String> {
    let path = __RT_DB_PATH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if __RT_DB_POSTGRES.load(std::sync::atomic::Ordering::SeqCst) {
        #[cfg(feature = "postgres")]
        {
            let pooled = __RT_PG_POOL.lock().unwrap_or_else(|e| e.into_inner()).pop();
            match pooled {
                Some(client) if !client.is_closed() => Ok(__RtConn::Postgres(client)),
                _ => __rt_pg_connect(&path).map(__RtConn::Postgres),
            }
        }
        #[cfg(not(feature = "postgres"))]
        Err("this server was built without PostgreSQL".to_string())
    } else {
        __rt_db_connect(&path).map(__RtConn::Sqlite)
    }
}

/// Gives a healthy PostgreSQL connection back to the pool.
fn __rt_release(conn: __RtConn) {
    #[cfg(not(feature = "postgres"))]
    drop(conn);
    #[cfg(feature = "postgres")]
    if let __RtConn::Postgres(client) = conn {
        let mut pool = __RT_PG_POOL.lock().unwrap_or_else(|e| e.into_inner());
        if !client.is_closed() && pool.len() < 16 {
            pool.push(client);
        }
    }
}

/// A `?` value sent to PostgreSQL as the type the server expects for it.
#[cfg(feature = "postgres")]
struct __RtPg<'a>(&'a IrqDbValue);

#[cfg(feature = "postgres")]
impl std::fmt::Debug for __RtPg<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

#[cfg(feature = "postgres")]
impl postgres::types::ToSql for __RtPg<'_> {
    fn to_sql(
        &self,
        ty: &postgres::types::Type,
        out: &mut postgres::types::private::BytesMut,
    ) -> Result<postgres::types::IsNull, Box<dyn std::error::Error + Sync + Send>> {
        let t = postgres::types::Type::clone(ty);
        match self.0 {
            IrqDbValue::Null => Ok(postgres::types::IsNull::Yes),
            IrqDbValue::Int(n) => {
                if t == postgres::types::Type::INT8 {
                    n.to_sql(ty, out)
                } else if t == postgres::types::Type::INT4 {
                    i32::try_from(*n)?.to_sql(ty, out)
                } else if t == postgres::types::Type::INT2 {
                    i16::try_from(*n)?.to_sql(ty, out)
                } else if t == postgres::types::Type::BOOL {
                    (*n != 0).to_sql(ty, out)
                } else {
                    Err(format!("an integer cannot be sent as {}", t).into())
                }
            }
            IrqDbValue::Text(s) => s.as_str().to_sql(ty, out),
        }
    }

    fn accepts(_: &postgres::types::Type) -> bool {
        true
    }

    fn to_sql_checked(
        &self,
        ty: &postgres::types::Type,
        out: &mut postgres::types::private::BytesMut,
    ) -> Result<postgres::types::IsNull, Box<dyn std::error::Error + Sync + Send>> {
        self.to_sql(ty, out)
    }
}

/// `?` placeholders as PostgreSQL's `$1, $2, ...`, outside quotes.
pub(crate) fn __rt_pg_placeholders(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len() + 8);
    let (mut n, mut quote) = (0, None::<char>);
    for c in sql.chars() {
        match (c, quote) {
            ('\'' | '"', None) => {
                quote = Some(c);
                out.push(c);
            }
            (q, Some(open)) if q == open => {
                quote = None;
                out.push(c);
            }
            ('?', None) => {
                n += 1;
                out.push_str(&format!("${n}"));
            }
            _ => out.push(c),
        }
    }
    out
}

/// A migration in the portable subset, as PostgreSQL writes it: SQLite's
/// `INTEGER PRIMARY KEY` (a 64-bit id the database assigns) becomes an identity
/// column, and `INTEGER` becomes `BIGINT` (IRQ's integers are 64-bit).
pub(crate) fn __rt_pg_dialect(sql: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let mut quote = None::<char>;
    let flush = |word: &mut String, out: &mut String| {
        if word.eq_ignore_ascii_case("INTEGER") {
            out.push_str("BIGINT");
        } else {
            out.push_str(word);
        }
        word.clear();
    };
    for c in sql.chars() {
        if quote.is_none() && (c.is_ascii_alphanumeric() || c == '_') {
            word.push(c);
            continue;
        }
        flush(&mut word, &mut out);
        match (c, quote) {
            ('\'' | '"', None) => quote = Some(c),
            (q, Some(open)) if q == open => quote = None,
            _ => {}
        }
        out.push(c);
    }
    flush(&mut word, &mut out);
    // `BIGINT PRIMARY KEY` (from `INTEGER PRIMARY KEY`) is assigned by the database.
    let upper = out.to_ascii_uppercase();
    let mut result = String::new();
    let mut at = 0;
    while let Some(found) = upper[at..].find("BIGINT PRIMARY KEY") {
        result.push_str(&out[at..at + found]);
        result.push_str("BIGINT GENERATED BY DEFAULT AS IDENTITY PRIMARY KEY");
        at += found + "BIGINT PRIMARY KEY".len();
    }
    result.push_str(&out[at..]);
    result
}

impl __RtConn {
    fn batch(&mut self, sql: &str) -> Result<(), String> {
        match self {
            __RtConn::Sqlite(c) => c.execute_batch(sql).map_err(|e| e.to_string()),
            #[cfg(feature = "postgres")]
            __RtConn::Postgres(c) => c.batch_execute(sql).map_err(|e| __rt_pg_error(&e)),
        }
    }

    /// Runs one statement with `?` values. `op` is the IRQ built-in:
    /// `query`, `query_one` and `query_opt` read rows (and must not change data),
    /// `execute` returns the rows changed, `insert` the new row's id.
    fn run(&mut self, op: &str, sql: &str, params: &[IrqDbValue]) -> Result<__RtDbOut, String> {
        let reads = op == "query" || op == "query_one" || op == "query_opt";
        match self {
            __RtConn::Sqlite(conn) => {
                let mut stmt = conn.prepare_cached(sql).map_err(|e| e.to_string())?;
                let bound: Vec<rusqlite::types::Value> = params.iter().map(__rt_db_bind).collect();
                if reads != stmt.readonly() {
                    return Err(if reads {
                        format!("`{op}` only reads; use `execute` or `insert` to change data")
                    } else {
                        format!("`{op}` changes data; use `query` to read")
                    });
                }
                if reads {
                    let columns: Vec<String> =
                        stmt.column_names().iter().map(|c| c.to_string()).collect();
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
                                rusqlite::types::ValueRef::Real(_)
                                | rusqlite::types::ValueRef::Blob(_) => {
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
            }
            #[cfg(feature = "postgres")]
            __RtConn::Postgres(client) => {
                let sql = __rt_pg_placeholders(sql);
                let wrapped: Vec<__RtPg<'_>> = params.iter().map(__RtPg).collect();
                let refs: Vec<&(dyn postgres::types::ToSql + Sync)> = wrapped
                    .iter()
                    .map(|p| p as &(dyn postgres::types::ToSql + Sync))
                    .collect();
                if reads {
                    let rows = client
                        .query(sql.as_str(), &refs)
                        .map_err(|e| __rt_pg_error(&e))?;
                    let stmt = client
                        .prepare(sql.as_str())
                        .map_err(|e| __rt_pg_error(&e))?;
                    let columns: Vec<String> = stmt
                        .columns()
                        .iter()
                        .map(|c| c.name().to_string())
                        .collect();
                    let mut out = Vec::new();
                    for row in rows.iter().take(if op == "query" { usize::MAX } else { 1 }) {
                        let mut values = Vec::with_capacity(columns.len());
                        for (i, column) in row.columns().iter().enumerate() {
                            values.push(__rt_pg_value(row, i, column.type_(), column.name())?);
                        }
                        out.push(values);
                    }
                    Ok(__RtDbOut::Rows(columns, out))
                } else if op == "insert" {
                    let table = __rt_insert_table(&sql)
                        .ok_or_else(|| "`insert` runs `INSERT INTO table ...`".to_string())?;
                    let key: String = client
                        .query_one(
                            "SELECT a.attname::text FROM pg_index i JOIN pg_attribute a ON a.attrelid = i.indrelid AND a.attnum = ANY(i.indkey) WHERE i.indrelid = to_regclass($1) AND i.indisprimary",
                            &[&table],
                        )
                        .map_err(|_| format!("table `{table}` needs a one-column primary key for `insert`"))?
                        .get(0);
                    let row = client
                        .query_one(format!("{sql} RETURNING \"{key}\"").as_str(), &refs)
                        .map_err(|e| __rt_pg_error(&e))?;
                    Ok(__RtDbOut::Inserted(
                        row.try_get::<_, i64>(0).map_err(|e| e.to_string())?,
                    ))
                } else {
                    let changed = client
                        .execute(sql.as_str(), &refs)
                        .map_err(|e| __rt_pg_error(&e))?;
                    Ok(__RtDbOut::Changed(changed))
                }
            }
        }
    }
}

/// A PostgreSQL error as its own message (without the connection's details).
#[cfg(feature = "postgres")]
fn __rt_pg_error(e: &postgres::Error) -> String {
    match e.as_db_error() {
        Some(db) => format!("PostgreSQL: {}", db.message()),
        None => format!("PostgreSQL: {e}"),
    }
}

/// The table an `INSERT INTO table ...` writes.
fn __rt_insert_table(sql: &str) -> Option<String> {
    let mut words = sql.split_whitespace();
    let (insert, into, table) = (words.next()?, words.next()?, words.next()?);
    if !insert.eq_ignore_ascii_case("INSERT") || !into.eq_ignore_ascii_case("INTO") {
        return None;
    }
    let table = table.split('(').next()?.trim_matches('"');
    (!table.is_empty()).then(|| table.to_string())
}

/// One PostgreSQL value as an IRQ column value.
#[cfg(feature = "postgres")]
fn __rt_pg_value(
    row: &postgres::Row,
    i: usize,
    ty: &postgres::types::Type,
    name: &str,
) -> Result<IrqDbValue, String> {
    let t = postgres::types::Type::clone(ty);
    let e = |e: postgres::Error| e.to_string();
    let int = |v: Option<i64>| v.map_or(IrqDbValue::Null, IrqDbValue::Int);
    Ok(if t == postgres::types::Type::INT8 {
        int(row.try_get::<_, Option<i64>>(i).map_err(e)?)
    } else if t == postgres::types::Type::INT4 {
        int(row.try_get::<_, Option<i32>>(i).map_err(e)?.map(i64::from))
    } else if t == postgres::types::Type::INT2 {
        int(row.try_get::<_, Option<i16>>(i).map_err(e)?.map(i64::from))
    } else if t == postgres::types::Type::BOOL {
        int(row.try_get::<_, Option<bool>>(i).map_err(e)?.map(i64::from))
    } else if t == postgres::types::Type::TEXT
        || t == postgres::types::Type::VARCHAR
        || t == postgres::types::Type::BPCHAR
        || t == postgres::types::Type::NAME
    {
        row.try_get::<_, Option<String>>(i)
            .map_err(e)?
            .map_or(IrqDbValue::Null, IrqDbValue::Text)
    } else {
        return Err(format!(
            "column `{name}` is {t}, which IRQ cannot read (use integers and text)"
        ));
    })
}

/// Opens this thread's connection and starts the request's transaction. In
/// SQLite a request that writes takes the write lock at once (`BEGIN
/// IMMEDIATE`), so it never fails half way because another request wrote first.
pub(crate) fn __rt_db_begin(write: bool) -> Result<(), String> {
    let mut conn = __rt_open()?;
    let begin = match (&conn, write) {
        (__RtConn::Sqlite(_), true) => "BEGIN IMMEDIATE",
        _ => "BEGIN",
    };
    if let Err(e) = conn.batch(begin) {
        return Err(e);
    }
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
        Some(mut conn) => {
            let ok = if commit {
                if conn.batch("COMMIT").is_ok() {
                    true
                } else {
                    let _ = conn.batch("ROLLBACK");
                    false
                }
            } else {
                let _ = conn.batch("ROLLBACK");
                true
            };
            __rt_release(conn);
            ok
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

/// Runs one statement on this thread's connection (see `__RtConn::run`).
pub(crate) fn __rt_db_run(op: &str, sql: &str, params: &[IrqDbValue]) -> Result<__RtDbOut, String> {
    __RT_DB.with(|db| {
        let mut db = db.borrow_mut();
        let conn = db
            .as_mut()
            .ok_or_else(|| "no database connection for this request".to_string())?;
        conn.run(op, sql, params)
    })
}

/// The framework's own tables, in the portable subset.
const __RT_DB_INTERNAL: &str = "CREATE TABLE IF NOT EXISTS irq_migrations (name TEXT PRIMARY KEY, sql TEXT NOT NULL); CREATE TABLE IF NOT EXISTS irq_sessions (token_hash TEXT PRIMARY KEY, user_id BIGINT NOT NULL, roles TEXT NOT NULL, expires_ms BIGINT NOT NULL);";

/// Applies the migrations not applied yet, in order, each in its own
/// transaction, and records them in `irq_migrations`. A migration that changed
/// after it was applied is an error: write a new one instead. `path` is the
/// SQLite file, or the PostgreSQL URL when `postgres` is set.
pub(crate) fn __rt_db_migrate(path: &str, migrations: &[(&str, &str)]) -> Result<usize, String> {
    let postgres = __RT_DB_POSTGRES.load(std::sync::atomic::Ordering::SeqCst);
    let mut conn = if postgres {
        #[cfg(feature = "postgres")]
        {
            __RtConn::Postgres(__rt_pg_connect(path)?)
        }
        #[cfg(not(feature = "postgres"))]
        return Err("this server was built without PostgreSQL".to_string());
    } else {
        let c = __rt_db_connect(path)?;
        c.execute_batch("PRAGMA journal_mode = WAL;")
            .map_err(|e| e.to_string())?;
        __RtConn::Sqlite(c)
    };
    conn.batch(__RT_DB_INTERNAL)?;
    let mut applied = 0;
    for (name, sql) in migrations {
        let done = match conn.run(
            "query",
            "SELECT sql FROM irq_migrations WHERE name = ?",
            &[IrqDbValue::Text(name.to_string())],
        )? {
            __RtDbOut::Rows(_, rows) => match rows.first().and_then(|r| r.first()) {
                Some(IrqDbValue::Text(old)) => Some(old.clone()),
                _ => None,
            },
            _ => None,
        };
        match done {
            Some(old) if old == *sql => continue,
            Some(_) => {
                return Err(format!(
                    "migration {name} changed after it was applied; add a new migration instead"
                ));
            }
            None => {}
        }
        let script = if postgres {
            __rt_pg_dialect(sql)
        } else {
            sql.to_string()
        };
        conn.batch("BEGIN")?;
        let result = conn
            .batch(&script)
            .map_err(|e| format!("migration {name}: {e}"))
            .and_then(|_| {
                conn.run(
                    "execute",
                    "INSERT INTO irq_migrations (name, sql) VALUES (?, ?)",
                    &[
                        IrqDbValue::Text(name.to_string()),
                        IrqDbValue::Text(sql.to_string()),
                    ],
                )
                .map(|_| ())
            });
        match result {
            Ok(()) => conn.batch("COMMIT")?,
            Err(e) => {
                let _ = conn.batch("ROLLBACK");
                return Err(e);
            }
        }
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
    __rt_db_run(
        "execute",
        "INSERT INTO irq_sessions (token_hash, user_id, roles, expires_ms) VALUES (?, ?, ?, ?)",
        &[
            IrqDbValue::Text(__rt_sha256_hex(&token)),
            IrqDbValue::Int(user_id),
            IrqDbValue::Text(roles.join(",")),
            IrqDbValue::Int(__rt_now() + __SESSION_MS),
        ],
    )?;
    Ok(token)
}

/// Ends the session the request came with (`session` is its token hash).
pub(crate) fn __rt_end_session(session: &str) -> Result<(), String> {
    __rt_db_run(
        "execute",
        "DELETE FROM irq_sessions WHERE token_hash = ?",
        &[IrqDbValue::Text(session.to_string())],
    )
    .map(|_| ())
}

/// Who a bearer token belongs to: (user id, roles, token hash), if the session
/// exists and has not expired. Uses its own short connection.
pub(crate) fn __rt_auth_lookup(token: &str) -> Result<Option<(i64, Vec<String>, String)>, String> {
    if token.len() != 64 || !token.chars().all(|c| c.is_ascii_hexdigit()) {
        return Ok(None);
    }
    let hash = __rt_sha256_hex(token);
    let mut conn = __rt_open()?;
    let found = conn.run(
        "query",
        "SELECT user_id, roles FROM irq_sessions WHERE token_hash = ? AND expires_ms > ?",
        &[IrqDbValue::Text(hash.clone()), IrqDbValue::Int(__rt_now())],
    );
    __rt_release(conn);
    match found? {
        __RtDbOut::Rows(_, rows) => match rows.first().map(|r| (&r[0], &r[1])) {
            Some((IrqDbValue::Int(id), IrqDbValue::Text(roles))) => Ok(Some((
                *id,
                roles
                    .split(',')
                    .filter(|r| !r.is_empty())
                    .map(|r| r.to_string())
                    .collect(),
                hash,
            ))),
            _ => Ok(None),
        },
        _ => Ok(None),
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

/// A new, empty schema for one test file, and the URL whose connections use
/// it (`irq web test`).
#[cfg(feature = "postgres")]
pub(crate) fn __rt_pg_fresh_schema(url: &str, schema: &str) -> Result<String, String> {
    let mut client = __rt_pg_connect(url)?;
    client
        .batch_execute(&format!("CREATE SCHEMA \"{schema}\""))
        .map_err(|e| __rt_pg_error(&e))?;
    let sep = if url.contains('?') { '&' } else { '?' };
    Ok(format!("{url}{sep}options=-c%20search_path%3D{schema}"))
}

#[cfg(feature = "postgres")]
pub(crate) fn __rt_pg_drop_schema(url: &str, schema: &str) {
    __RT_PG_POOL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    if let Ok(mut client) = __rt_pg_connect(url) {
        let _ = client.batch_execute(&format!("DROP SCHEMA \"{schema}\" CASCADE"));
    }
}
