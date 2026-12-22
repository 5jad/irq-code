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
    /// The bits of a finite `f64` (REAL / DOUBLE PRECISION).
    Real(u64),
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
            IrqDbValue::Real(bits) => {
                let v = f64::from_bits(*bits);
                if t == postgres::types::Type::FLOAT4 {
                    (v as f32).to_sql(ty, out)
                } else if t == postgres::types::Type::FLOAT8 {
                    v.to_sql(ty, out)
                } else {
                    Err(format!("an f64 cannot be sent as {}", t).into())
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
                                rusqlite::types::ValueRef::Real(v) => IrqDbValue::Real(v.to_bits()),
                                rusqlite::types::ValueRef::Blob(_) => {
                                    return Err(format!(
                                        "column `{}` holds a blob, which IRQ cannot read",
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
    } else if t == postgres::types::Type::FLOAT8 {
        row.try_get::<_, Option<f64>>(i)
            .map_err(e)?
            .map_or(IrqDbValue::Null, |v| IrqDbValue::Real(v.to_bits()))
    } else if t == postgres::types::Type::FLOAT4 {
        row.try_get::<_, Option<f32>>(i)
            .map_err(e)?
            .map_or(IrqDbValue::Null, |v| {
                IrqDbValue::Real(f64::from(v).to_bits())
            })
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
        IrqDbValue::Real(bits) => rusqlite::types::Value::Real(f64::from_bits(*bits)),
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
const __RT_DB_INTERNAL: &str = "CREATE TABLE IF NOT EXISTS irq_migrations (name TEXT PRIMARY KEY, sql TEXT NOT NULL); CREATE TABLE IF NOT EXISTS irq_sessions (token_hash TEXT PRIMARY KEY, user_id BIGINT NOT NULL, roles TEXT NOT NULL, expires_ms BIGINT NOT NULL); CREATE TABLE IF NOT EXISTS irq_tokens (token_hash TEXT PRIMARY KEY, purpose TEXT NOT NULL, user_id BIGINT NOT NULL, expires_ms BIGINT NOT NULL);";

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

/// The longest a one-time token lives, in minutes (a week).
const __RT_TOKEN_MINUTES: u64 = 7 * 24 * 60;

/// A one-time token for `purpose` and `user_id` (a password reset, an email
/// confirmation), valid for `minutes` (1 .. a week). Only its SHA-256 is kept,
/// in the request's transaction; the user's earlier tokens for the same
/// purpose stop working, so only the newest link does.
pub(crate) fn __rt_issue_token(
    purpose: &str,
    user_id: i64,
    minutes: u64,
) -> Result<String, String> {
    let minutes = minutes.clamp(1, __RT_TOKEN_MINUTES);
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    let token: String = bytes.iter().map(|b| format!("{:02x}", b)).collect();
    let now = __rt_now();
    __rt_db_run(
        "execute",
        "DELETE FROM irq_tokens WHERE (purpose = ? AND user_id = ?) OR expires_ms <= ?",
        &[
            IrqDbValue::Text(purpose.to_string()),
            IrqDbValue::Int(user_id),
            IrqDbValue::Int(now),
        ],
    )?;
    __rt_db_run(
        "execute",
        "INSERT INTO irq_tokens (token_hash, purpose, user_id, expires_ms) VALUES (?, ?, ?, ?)",
        &[
            IrqDbValue::Text(__rt_sha256_hex(&token)),
            IrqDbValue::Text(purpose.to_string()),
            IrqDbValue::Int(user_id),
            IrqDbValue::Int(now + minutes as i64 * 60_000),
        ],
    )?;
    Ok(token)
}

/// The user a token was issued to, once: the token is deleted as it is
/// used. `Err("InvalidToken")` for a token that is unknown, for another
/// purpose, expired or already used (all alike, so none can be told apart).
pub(crate) fn __rt_redeem_token(purpose: &str, token: &str) -> Result<i64, String> {
    let invalid = || Err("InvalidToken".to_string());
    if token.len() != 64 || !token.chars().all(|c| c.is_ascii_hexdigit()) {
        return invalid();
    }
    let hash = __rt_sha256_hex(&token.to_ascii_lowercase());
    let found = __rt_db_run(
        "query",
        "SELECT user_id FROM irq_tokens WHERE token_hash = ? AND purpose = ? AND expires_ms > ?",
        &[
            IrqDbValue::Text(hash.clone()),
            IrqDbValue::Text(purpose.to_string()),
            IrqDbValue::Int(__rt_now()),
        ],
    )?;
    let user = match found {
        __RtDbOut::Rows(_, rows) => match rows.first().map(|r| &r[0]) {
            Some(IrqDbValue::Int(id)) => *id,
            _ => return invalid(),
        },
        _ => return invalid(),
    };
    // Deleting it is what uses it: of two requests with one token, one wins.
    match __rt_db_run(
        "execute",
        "DELETE FROM irq_tokens WHERE token_hash = ?",
        &[IrqDbValue::Text(hash)],
    )? {
        __RtDbOut::Changed(1) => Ok(user),
        _ => invalid(),
    }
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
// `http_get` and `http_post` (and their `_with` forms, which add headers)
// reach only the hosts irq.toml lists in `[http] allow`, exactly. This is what
// keeps a URL built from user input from reaching an internal address (SSRF).
// HTTPS only; plain HTTP is accepted for localhost, for local tests. Redirects
// are not followed (a redirect could leave the allowed hosts), replies are
// limited to `[http] max_reply_kib` (1 MiB), and a request times out after
// `[http] timeout_seconds` (10). Any status other than 2xx is an error.

static __RT_HTTP_ALLOW: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
static __RT_HTTP_TIMEOUT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(10);
static __RT_HTTP_MAX_REPLY: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1024 * 1024);

pub(crate) fn __rt_http_set_allow(hosts: &[String]) {
    *__RT_HTTP_ALLOW.lock().unwrap_or_else(|e| e.into_inner()) = hosts.to_vec();
}

pub(crate) fn __rt_http_set_limits(timeout_seconds: u64, max_reply_bytes: u64) {
    __RT_HTTP_TIMEOUT.store(timeout_seconds, std::sync::atomic::Ordering::Relaxed);
    __RT_HTTP_MAX_REPLY.store(max_reply_bytes, std::sync::atomic::Ordering::Relaxed);
}

/// Headers a program may not set: the client sets these itself, and a wrong
/// one would let a request smuggle another.
const __RT_HTTP_RESERVED: &[&str] = &[
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "upgrade",
    "te",
    "trailer",
    "keep-alive",
    "proxy-connection",
];

/// The headers of an `_with` call, sent as `name\nvalue\n...`: each name a
/// token, no line breaks anywhere, none of the reserved ones.
pub(crate) fn __rt_http_headers(encoded: &str) -> Result<Vec<(String, String)>, String> {
    if encoded.is_empty() {
        return Ok(Vec::new());
    }
    let parts: Vec<&str> = encoded.split('\n').collect();
    if parts.len() % 2 != 0 {
        return Err("malformed headers".to_string());
    }
    let mut headers = Vec::new();
    for pair in parts.chunks(2) {
        let (name, value) = (pair[0], pair[1]);
        let token = !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
        if !token {
            return Err(format!("header name {name:?} is not a token"));
        }
        if __RT_HTTP_RESERVED.contains(&name.to_ascii_lowercase().as_str()) {
            return Err(format!(
                "header {name} is set by the client, not the program"
            ));
        }
        if value
            .bytes()
            .any(|b| b == b'\r' || b == 0 || (b < 0x20 && b != b'\t') || b == 0x7f)
        {
            return Err(format!(
                "header {name} has a control character in its value"
            ));
        }
        headers.push((name.to_string(), value.to_string()));
    }
    Ok(headers)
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
pub(crate) fn __rt_http(
    method: &str,
    url: &str,
    body: Option<&str>,
    headers: &str,
) -> Result<String, String> {
    let authority = __rt_url_authority(url)?;
    let headers = __rt_http_headers(headers).map_err(|e| format!("{method} {authority}: {e}"))?;
    let timeout = __RT_HTTP_TIMEOUT.load(std::sync::atomic::Ordering::Relaxed);
    let max_reply = __RT_HTTP_MAX_REPLY.load(std::sync::atomic::Ordering::Relaxed);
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
        .timeout_global(Some(std::time::Duration::from_secs(timeout)))
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .build()
        .new_agent();
    let reply = match body {
        None => {
            let mut request = agent.get(url);
            for (name, value) in &headers {
                request = request.header(name.as_str(), value.as_str());
            }
            request.call()
        }
        Some(json) => {
            let mut request = agent.post(url);
            if !headers
                .iter()
                .any(|(n, _)| n.eq_ignore_ascii_case("content-type"))
            {
                request = request.header("Content-Type", "application/json");
            }
            for (name, value) in &headers {
                request = request.header(name.as_str(), value.as_str());
            }
            request.send(json)
        }
    };
    // The log gets the host and a kind of failure, never the URL (it may carry
    // a secret in its query).
    let failed = |e: &ureq::Error| {
        let kind = match e {
            ureq::Error::Timeout(_) => "timed out",
            ureq::Error::HostNotFound => "host not found",
            ureq::Error::ConnectionFailed => "connection failed",
            ureq::Error::BodyExceedsLimit(_) => "reply larger than [http] max_reply_kib",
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
        .limit(max_reply)
        .read_to_string()
        .map_err(|e| failed(&e))
}

/// `http_post_stream`: posts `body` and reads the reply as it arrives. A reply
/// of server-sent events (`data: {...}` lines, as model APIs stream) yields one
/// chunk per event: the first of `paths` (JSON pointers such as
/// `/choices/0/delta/content`) that names a string in it. Any other reply is
/// one JSON document, read the same way. Each chunk goes to `publish` at once
/// (the events runtime, which sends it to the topic's streams); the chunks
/// together are returned.
pub(crate) fn __rt_http_stream(
    url: &str,
    body: &str,
    headers: &str,
    paths: &[&str],
    publish: &dyn Fn(&str),
) -> Result<String, String> {
    use std::io::BufRead;
    let authority = __rt_url_authority(url)?;
    let headers = __rt_http_headers(headers).map_err(|e| format!("POST {authority}: {e}"))?;
    let timeout = __RT_HTTP_TIMEOUT.load(std::sync::atomic::Ordering::Relaxed);
    let max_reply = __RT_HTTP_MAX_REPLY.load(std::sync::atomic::Ordering::Relaxed);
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
        .timeout_global(Some(std::time::Duration::from_secs(timeout)))
        .max_redirects(0)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .build()
        .new_agent();
    let mut request = agent.post(url);
    if !headers
        .iter()
        .any(|(n, _)| n.eq_ignore_ascii_case("content-type"))
    {
        request = request.header("Content-Type", "application/json");
    }
    for (name, value) in &headers {
        request = request.header(name.as_str(), value.as_str());
    }
    let failed = |kind: &str| format!("POST {authority}: {kind}");
    let reply = request.send(body).map_err(|e| {
        failed(match e {
            ureq::Error::Timeout(_) => "timed out",
            ureq::Error::HostNotFound => "host not found",
            ureq::Error::ConnectionFailed => "connection failed",
            _ => "request failed",
        })
    })?;
    let status = reply.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(failed(&format!("status {status}")));
    }
    let reader = reply
        .into_body()
        .into_with_config()
        .limit(max_reply)
        .reader();
    let mut lines = std::io::BufReader::new(reader);
    let mut whole = String::new();
    let mut plain = String::new();
    let mut events = false;
    let mut line = String::new();
    loop {
        line.clear();
        match lines.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => return Err(failed("reply cut off, too large or too slow")),
        }
        let Some(data) = line.trim_end().strip_prefix("data:") else {
            if !events {
                plain.push_str(&line);
            }
            continue;
        };
        events = true;
        let data = data.trim();
        if data == "[DONE]" {
            break;
        }
        // Plain Rust for both editions: no `let` chains in this file.
        let chunk = paths
            .iter()
            .find_map(|p| __rt_json_pointer(data, p))
            .unwrap_or_default();
        if !chunk.is_empty() {
            publish(&chunk);
            whole.push_str(&chunk);
        }
    }
    if !events {
        if let Some(text) = paths
            .iter()
            .find_map(|p| __rt_json_pointer(plain.trim(), p))
        {
            publish(&text);
            whole = text;
        }
    }
    Ok(whole)
}

// ---------------------------------------------------------------- sandbox
//
// `sandbox_check`, `sandbox_run` and `sandbox_verify` hand IRQ source (written
// by a language model, say) to the `irq` program, in a process of its own: an
// empty environment, no input, capped memory (Linux) and CPU time (Unix), a
// wall-clock limit, at most `__RT_SANDBOX_AT_ONCE` at a time. The answer is
// that program's JSON, or `{"status": ...}` saying why there is none.

static __RT_SANDBOX_BIN: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
static __RT_SANDBOX_RUNNING: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
static __RT_SANDBOX_NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
const __RT_SANDBOX_AT_ONCE: usize = 4;
const __RT_SANDBOX_SOURCE: usize = 256 * 1024;
const __RT_SANDBOX_OUTPUT: usize = 256 * 1024;

pub(crate) fn __rt_sandbox_set_binary(path: &str) {
    *__RT_SANDBOX_BIN.lock().unwrap_or_else(|e| e.into_inner()) = Some(path.to_string());
}

fn __rt_sandbox_status(status: &str, message: &str) -> String {
    let mut out = String::from("{\"status\":\"");
    out.push_str(status);
    out.push_str("\",\"message\":\"");
    for c in message.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
    out.push_str("\"}");
    out
}

struct __RtSandboxSlot;

impl Drop for __RtSandboxSlot {
    fn drop(&mut self) {
        __RT_SANDBOX_RUNNING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Runs `irq <command>` on `source`: `check`, `verify`, or `run` (the
/// interpreter, calling `function` with `args`, printed output captured).
pub(crate) fn __rt_sandbox(command: &str, source: &str, function: &str, args: &[String]) -> String {
    use std::io::Read;
    if source.len() > __RT_SANDBOX_SOURCE {
        return __rt_sandbox_status("error", "the source is larger than 256 KiB");
    }
    if __RT_SANDBOX_RUNNING.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        >= __RT_SANDBOX_AT_ONCE
    {
        __RT_SANDBOX_RUNNING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        return __rt_sandbox_status("busy", "too many programs are running; try again");
    }
    let _slot = __RtSandboxSlot;
    let binary = __RT_SANDBOX_BIN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .or_else(|| std::env::var("IRQ_BIN").ok())
        .unwrap_or_else(|| "irq".to_string());
    let n = __RT_SANDBOX_NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("irq-sandbox-{}-{}", std::process::id(), n));
    let file = dir.join("main.irq");
    if std::fs::create_dir_all(&dir).is_err() || std::fs::write(&file, source).is_err() {
        return __rt_sandbox_status(
            "unavailable",
            "cannot write the program to a temporary file",
        );
    }
    let path = file.to_string_lossy().to_string();
    let verify = command == "verify";
    let seconds: u64 = if verify { 30 } else { 10 };
    let mut argv: Vec<String> = vec![
        "__sandbox".to_string(),
        "1024".to_string(),
        (seconds + 1).to_string(),
    ];
    match command {
        "run" => {
            argv.extend([
                "__mcp-run".to_string(),
                path.clone(),
                function.to_string(),
                "10000000".to_string(),
            ]);
            argv.extend(args.iter().cloned());
        }
        "verify" => argv.extend(["verify".to_string(), path.clone()]),
        _ => argv.extend(["check".to_string(), path.clone()]),
    }
    let mut child = std::process::Command::new(&binary);
    child
        .args(&argv)
        .env_clear()
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    // The solver is a program of its own; Windows processes need these to start.
    let mut keep: Vec<&str> = vec!["SystemRoot", "SYSTEMROOT", "TEMP", "TMP"];
    if verify {
        keep.extend(["PATH", "IRQ_Z3"]);
    }
    for name in keep {
        if let Ok(value) = std::env::var(name) {
            child.env(name, value);
        }
    }
    let answer = match child.spawn() {
        Err(_) => __rt_sandbox_status(
            "unavailable",
            "the irq program was not found: install it, or set IRQ_BIN to its path",
        ),
        Ok(mut child) => {
            let reader = child.stdout.take().map(|mut out| {
                std::thread::spawn(move || {
                    let mut kept = Vec::new();
                    let mut buffer = [0u8; 8192];
                    while let Ok(n) = out.read(&mut buffer) {
                        if n == 0 {
                            break;
                        }
                        let room = __RT_SANDBOX_OUTPUT.saturating_sub(kept.len());
                        kept.extend_from_slice(&buffer[..n.min(room)]);
                    }
                    kept
                })
            });
            let started = std::time::Instant::now();
            let timed_out = loop {
                match child.try_wait() {
                    Ok(Some(_)) => break false,
                    Ok(None) if started.elapsed() >= std::time::Duration::from_secs(seconds) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        break true;
                    }
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(2)),
                    Err(_) => break false,
                }
            };
            let out = reader.and_then(|r| r.join().ok()).unwrap_or_default();
            let text = String::from_utf8_lossy(&out).trim().to_string();
            if timed_out {
                __rt_sandbox_status("timeout", "the program was stopped at its time limit")
            } else if text.starts_with('{') && text.ends_with('}') {
                let mut escaped = String::new();
                for c in path.chars() {
                    match c {
                        '\\' => escaped.push_str("\\\\"),
                        '"' => escaped.push_str("\\\""),
                        c => escaped.push(c),
                    }
                }
                text.replace(&escaped, "main.irq")
            } else {
                __rt_sandbox_status(
                    "resource_limit",
                    "the program was stopped: it used more memory or CPU time than allowed",
                )
            }
        }
    };
    let _ = std::fs::remove_dir_all(&dir);
    answer
}

/// The string at a JSON pointer (`/a/0/b`) in a JSON document, if there is one.
pub(crate) fn __rt_json_pointer(json: &str, pointer: &str) -> Option<String> {
    let mut parser = __RtJsonWalk {
        bytes: json.as_bytes(),
        at: 0,
    };
    let steps: Vec<String> = pointer
        .strip_prefix('/')?
        .split('/')
        .map(|s| s.replace("~1", "/").replace("~0", "~"))
        .collect();
    parser.find(&steps, 0)
}

struct __RtJsonWalk<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl __RtJsonWalk<'_> {
    fn space(&mut self) {
        while self
            .bytes
            .get(self.at)
            .is_some_and(|b| b.is_ascii_whitespace())
        {
            self.at += 1;
        }
    }

    /// Walks the value here along `steps`; the string at their end.
    fn find(&mut self, steps: &[String], depth: usize) -> Option<String> {
        if depth > 64 {
            return None;
        }
        self.space();
        let Some((step, rest)) = steps.split_first() else {
            return self.string();
        };
        match self.bytes.get(self.at)? {
            b'{' => {
                self.at += 1;
                loop {
                    self.space();
                    if self.bytes.get(self.at) == Some(&b'}') {
                        return None;
                    }
                    let key = self.string()?;
                    self.space();
                    if self.bytes.get(self.at) != Some(&b':') {
                        return None;
                    }
                    self.at += 1;
                    if key == *step {
                        return self.find(rest, depth + 1);
                    }
                    self.skip(depth + 1)?;
                    self.space();
                    match self.bytes.get(self.at)? {
                        b',' => self.at += 1,
                        _ => return None,
                    }
                }
            }
            b'[' => {
                let index: usize = step.parse().ok()?;
                self.at += 1;
                for _ in 0..index {
                    self.space();
                    self.skip(depth + 1)?;
                    self.space();
                    if self.bytes.get(self.at) != Some(&b',') {
                        return None;
                    }
                    self.at += 1;
                }
                self.space();
                if self.bytes.get(self.at) == Some(&b']') {
                    return None;
                }
                self.find(rest, depth + 1)
            }
            _ => None,
        }
    }

    /// Skips one value.
    fn skip(&mut self, depth: usize) -> Option<()> {
        if depth > 64 {
            return None;
        }
        self.space();
        match self.bytes.get(self.at)? {
            b'"' => self.string().map(|_| ()),
            open @ (b'{' | b'[') => {
                let close = if *open == b'{' { b'}' } else { b']' };
                self.at += 1;
                loop {
                    self.space();
                    if self.bytes.get(self.at) == Some(&close) {
                        self.at += 1;
                        return Some(());
                    }
                    if close == b'}' {
                        self.string()?;
                        self.space();
                        if self.bytes.get(self.at) != Some(&b':') {
                            return None;
                        }
                        self.at += 1;
                    }
                    self.skip(depth + 1)?;
                    self.space();
                    match self.bytes.get(self.at)? {
                        b',' => self.at += 1,
                        b if *b == close => {}
                        _ => return None,
                    }
                }
            }
            _ => {
                let start = self.at;
                while self
                    .bytes
                    .get(self.at)
                    .is_some_and(|b| !matches!(b, b',' | b'}' | b']') && !b.is_ascii_whitespace())
                {
                    self.at += 1;
                }
                (self.at > start).then_some(())
            }
        }
    }

    /// A JSON string here, decoded.
    fn string(&mut self) -> Option<String> {
        if self.bytes.get(self.at) != Some(&b'"') {
            return None;
        }
        self.at += 1;
        let mut out = String::new();
        loop {
            let start = self.at;
            while self
                .bytes
                .get(self.at)
                .is_some_and(|b| *b != b'"' && *b != b'\\')
            {
                self.at += 1;
            }
            out.push_str(std::str::from_utf8(&self.bytes[start..self.at]).ok()?);
            match self.bytes.get(self.at)? {
                b'"' => {
                    self.at += 1;
                    return Some(out);
                }
                _ => {
                    self.at += 1;
                    let escape = *self.bytes.get(self.at)?;
                    self.at += 1;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let mut unit = self.hex4()?;
                            if (0xD800..0xDC00).contains(&unit)
                                && self.bytes.get(self.at..self.at + 2) == Some(b"\\u")
                            {
                                self.at += 2;
                                let low = self.hex4()?;
                                unit = 0x10000
                                    + ((unit - 0xD800) << 10)
                                    + (low.checked_sub(0xDC00)?);
                            }
                            out.push(char::from_u32(unit).unwrap_or('\u{fffd}'));
                        }
                        _ => return None,
                    }
                }
            }
        }
    }

    fn hex4(&mut self) -> Option<u32> {
        let digits = std::str::from_utf8(self.bytes.get(self.at..self.at + 4)?).ok()?;
        self.at += 4;
        u32::from_str_radix(digits, 16).ok()
    }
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

// ---------------------------------------------------------------- mail sender
//
// Delivers the outbox (`.eml` files that http_runtime.rs writes) by SMTP:
// implicit TLS (port 465) checked against the Mozilla roots, or plain text
// only to this machine (`localhost`, for a local mail catcher). A message
// that is sent moves to `sent/`; one that fails is tried again after 1, 2, 4,
// ... minutes, and moves to `failed/` after 8 tries. The log names the
// outbox file and the kind of failure, never an address or a password.

/// One SMTP reply: its code, after reading every line of it.
fn __rt_smtp_reply<S: std::io::Read>(stream: &mut S) -> Result<u16, String> {
    let mut line = Vec::new();
    loop {
        let mut byte = [0u8; 1];
        match stream.read(&mut byte) {
            Ok(0) => return Err("the server closed the connection".into()),
            Ok(_) => {}
            Err(_) => return Err("no reply from the server".into()),
        }
        line.push(byte[0]);
        if line.ends_with(b"\r\n") {
            let text = String::from_utf8_lossy(&line).into_owned();
            let code: u16 = text
                .get(..3)
                .and_then(|c| c.parse().ok())
                .ok_or("not an SMTP reply")?;
            if text.as_bytes().get(3) != Some(&b'-') {
                return Ok(code);
            }
            line.clear();
        }
        if line.len() > 4096 {
            return Err("an SMTP reply line is too long".into());
        }
    }
}

fn __rt_smtp_step<S: std::io::Read + std::io::Write>(
    stream: &mut S,
    command: &str,
    expect: &[u16],
    what: &str,
) -> Result<(), String> {
    if !command.is_empty() {
        stream
            .write_all(command.as_bytes())
            .and_then(|()| stream.write_all(b"\r\n"))
            .and_then(|()| stream.flush())
            .map_err(|_| format!("{what}: the connection failed"))?;
    }
    let code = __rt_smtp_reply(stream)?;
    if expect.contains(&code) {
        Ok(())
    } else {
        Err(format!("{what}: the server answered {code}"))
    }
}

fn __rt_smtp_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// One message over an open connection: greeting, EHLO, AUTH PLAIN when a
/// user is set, then the envelope and the data (lines starting with `.` doubled).
fn __rt_smtp_session<S: std::io::Read + std::io::Write>(
    stream: &mut S,
    login: Option<(&str, &str)>,
    from: &str,
    to: &str,
    message: &str,
) -> Result<(), String> {
    __rt_smtp_step(stream, "", &[220], "greeting")?;
    __rt_smtp_step(stream, "EHLO irq-web", &[250], "EHLO")?;
    if let Some((user, password)) = login {
        let token = __rt_smtp_base64(format!("\0{user}\0{password}").as_bytes());
        __rt_smtp_step(stream, &format!("AUTH PLAIN {token}"), &[235], "login")?;
    }
    __rt_smtp_step(stream, &format!("MAIL FROM:<{from}>"), &[250], "MAIL FROM")?;
    __rt_smtp_step(stream, &format!("RCPT TO:<{to}>"), &[250, 251], "RCPT TO")?;
    __rt_smtp_step(stream, "DATA", &[354], "DATA")?;
    let mut data = String::with_capacity(message.len() + 64);
    for line in message.split("\r\n") {
        if line.starts_with('.') {
            data.push('.');
        }
        data.push_str(line);
        data.push_str("\r\n");
    }
    while data.ends_with("\r\n\r\n") {
        data.truncate(data.len() - 2);
    }
    data.push_str(".");
    __rt_smtp_step(stream, &data, &[250], "the message")?;
    let _ = __rt_smtp_step(stream, "QUIT", &[221], "QUIT");
    Ok(())
}

/// Sends one message to `server` (`host:port`).
fn __rt_smtp_send(
    server: &str,
    login: Option<(&str, &str)>,
    from: &str,
    to: &str,
    message: &str,
) -> Result<(), String> {
    let host = server.rsplit_once(':').map_or(server, |(h, _)| h);
    let addresses: Vec<std::net::SocketAddr> = std::net::ToSocketAddrs::to_socket_addrs(server)
        .map_err(|_| "the SMTP host was not found".to_string())?
        .collect();
    let timeout = std::time::Duration::from_secs(20);
    // Every address the name has, in order: `localhost` may be `::1` first.
    let tcp = addresses
        .iter()
        .find_map(|a| std::net::TcpStream::connect_timeout(a, timeout).ok())
        .ok_or_else(|| "cannot connect to the SMTP server".to_string())?;
    let _ = tcp.set_read_timeout(Some(timeout));
    let _ = tcp.set_write_timeout(Some(timeout));
    let local = host == "localhost" || host == "127.0.0.1" || host == "[::1]";
    if local {
        let mut tcp = tcp;
        return __rt_smtp_session(&mut tcp, login, from, to, message);
    }
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|_| "TLS setup failed".to_string())?
    .with_root_certificates(roots)
    .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|_| "the SMTP host is not a valid name".to_string())?;
    let connection = rustls::ClientConnection::new(std::sync::Arc::new(config), name)
        .map_err(|_| "TLS setup failed".to_string())?;
    let mut tls = rustls::StreamOwned::new(connection, tcp);
    __rt_smtp_session(&mut tls, login, from, to, message)
}

/// The address in `Name <a@b>` or `a@b`.
fn __rt_mail_address(from: &str) -> String {
    match (from.rfind('<'), from.rfind('>')) {
        (Some(open), Some(close)) if open < close => from[open + 1..close].to_string(),
        _ => from.trim().to_string(),
    }
}

/// Starts the thread that delivers the outbox. `user_secret` and
/// `password_secret` name environment variables; their values are read here
/// and never printed.
#[allow(dead_code)]
pub(crate) fn __rt_mail_start_sender(
    server: &str,
    user_secret: Option<&str>,
    password_secret: Option<&str>,
    from: &str,
    outbox: &str,
) {
    let server = server.to_string();
    let login = match (user_secret, password_secret) {
        (Some(u), Some(p)) => match (std::env::var(u), std::env::var(p)) {
            (Ok(user), Ok(password)) => Some((user, password)),
            _ => {
                eprintln!(
                    "{{\"level\":\"warn\",\"mail\":\"the SMTP user or password variable is not set\"}}"
                );
                None
            }
        },
        _ => None,
    };
    let from = __rt_mail_address(from);
    let outbox = std::path::PathBuf::from(outbox);
    std::thread::spawn(move || {
        let mut tries: std::collections::BTreeMap<std::path::PathBuf, (u32, std::time::Instant)> =
            std::collections::BTreeMap::new();
        loop {
            let mut waiting: Vec<std::path::PathBuf> = std::fs::read_dir(&outbox)
                .map(|d| {
                    d.filter_map(Result::ok)
                        .map(|e| e.path())
                        .filter(|p| p.extension().is_some_and(|x| x == "eml"))
                        .collect()
                })
                .unwrap_or_default();
            waiting.sort();
            for path in waiting {
                if tries
                    .get(&path)
                    .is_some_and(|(_, next)| std::time::Instant::now() < *next)
                {
                    continue;
                }
                let Ok(content) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let Some((first, message)) = content.split_once("\r\n") else {
                    continue;
                };
                let to = first
                    .strip_prefix("X-Irq-Envelope-To: ")
                    .unwrap_or("")
                    .to_string();
                let login = login.as_ref().map(|(u, p)| (u.as_str(), p.as_str()));
                let file = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let outcome = __rt_smtp_send(&server, login, &from, &to, message);
                let (count, _) = tries
                    .get(&path)
                    .copied()
                    .unwrap_or((0, std::time::Instant::now()));
                let place = match &outcome {
                    Ok(()) => Some("sent"),
                    Err(_) if count + 1 >= 8 => Some("failed"),
                    Err(_) => None,
                };
                match &outcome {
                    Ok(()) => {
                        eprintln!("{{\"level\":\"info\",\"mail\":\"sent\",\"file\":\"{file}\"}}")
                    }
                    Err(e) => eprintln!(
                        "{{\"level\":\"warn\",\"mail\":\"not sent\",\"file\":\"{file}\",\"try\":{},\"why\":\"{}\"}}",
                        count + 1,
                        e.replace('"', "'")
                    ),
                }
                match place {
                    Some(folder) => {
                        let _ = std::fs::create_dir_all(outbox.join(folder));
                        let _ = std::fs::rename(&path, outbox.join(folder).join(&file));
                        tries.remove(&path);
                    }
                    None => {
                        let wait = std::time::Duration::from_secs(60 * (1u64 << count.min(6)));
                        tries.insert(path.clone(), (count + 1, std::time::Instant::now() + wait));
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    });
}

// ---------------------------------------------------------------- images
//
// `thumbnail` scales a stored PNG or JPEG down to a width, keeping its shape.
// Decoding is limited (8192 pixels a side, 256 MiB), so a crafted file cannot
// take the server's memory; anything that does not decode is `InvalidImage`.

pub(crate) fn __rt_image_resize(bytes: &[u8], extension: &str, width: u32) -> Option<Vec<u8>> {
    let format = match extension {
        "png" => image::ImageFormat::Png,
        "jpg" => image::ImageFormat::Jpeg,
        _ => return None,
    };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let picture = reader.decode().ok()?;
    let width = width.clamp(1, 2048);
    let picture = if picture.width() > width {
        let height = (u64::from(picture.height()) * u64::from(width) / u64::from(picture.width()))
            .max(1) as u32;
        picture.thumbnail_exact(width, height)
    } else {
        picture
    };
    let mut out = std::io::Cursor::new(Vec::new());
    match format {
        image::ImageFormat::Png => picture.write_to(&mut out, image::ImageFormat::Png).ok()?,
        _ => {
            let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
            picture.to_rgb8().write_with_encoder(encoder).ok()?
        }
    }
    Some(out.into_inner())
}
