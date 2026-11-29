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
        "PRAGMA journal_mode = WAL; CREATE TABLE IF NOT EXISTS irq_migrations (name TEXT PRIMARY KEY, sql TEXT NOT NULL);",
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
