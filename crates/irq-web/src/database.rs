//! The app's database, as `irq web check` sees it.
//!
//! - **Migrations** are `db/migrations/NNNN_<feature>_<what>.sql`, applied in
//!   order. A migration's feature owns the tables it creates.
//! - **Every SQL literal is prepared** against the schema the migrations build,
//!   in an in-memory SQLite, before the app runs. That catches unknown tables
//!   and columns, a `?` count that does not match the values, a query that
//!   writes, and a row type whose fields are not the query's columns.
//! - **Table ownership**: SQL in a feature reads and writes only that
//!   feature's tables. SQLite's authorizer reports exactly which tables a
//!   statement touches, so this is not a guess from the SQL text.

use crate::{Migration, WebApp, WebDiagnostic};
use irq_hir::{ExpressionKind, Module, Type};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Reads `db/migrations/`: every file is `NNNN_<feature>_<what>.sql`, numbers
/// unique, and the feature one of the app's.
pub(crate) fn load_migrations(
    root: &Path,
    features: &[String],
) -> Result<Vec<Migration>, Vec<WebDiagnostic>> {
    let dir = Path::new("db").join("migrations");
    let Ok(entries) = std::fs::read_dir(root.join(&dir)) else {
        return Ok(Vec::new());
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    let mut problems = Vec::new();
    let mut out: Vec<Migration> = Vec::new();
    for name in names {
        let file = dir.join(&name);
        let bad = |m: String| WebDiagnostic::web(Some(file.clone()), None, m);
        let shape =
            "a migration is named `NNNN_<feature>_<what>.sql`, such as `0001_orders_create.sql`";
        let Some(stem) = name.strip_suffix(".sql") else {
            problems.push(bad(format!(
                "only .sql files belong in db/migrations/; {shape}"
            )));
            continue;
        };
        let (number, rest) = stem.split_at(stem.len().min(4));
        if number.len() != 4
            || !number.chars().all(|c| c.is_ascii_digit())
            || !rest.starts_with('_')
            || !rest[1..]
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        {
            problems.push(bad(shape.into()));
            continue;
        }
        // The longest feature name that the rest starts with, then `_what`.
        let feature = features
            .iter()
            .filter(|f| rest[1..].starts_with(&format!("{f}_")) && rest.len() > f.len() + 2)
            .max_by_key(|f| f.len());
        let Some(feature) = feature else {
            problems.push(bad(format!(
                "`{name}`: after the number comes the feature that owns the change ({}), then what it does",
                features.join(", ")
            )));
            continue;
        };
        if let Some(previous) = out.iter().find(|m| m.name[..4] == *number) {
            problems.push(bad(format!(
                "migration number {number} is used twice (also {})",
                previous.name
            )));
            continue;
        }
        match crate::read(root, &file) {
            Ok(sql) => out.push(Migration {
                name: stem.to_owned(),
                file,
                feature: feature.clone(),
                sql,
            }),
            Err(e) => problems.push(e),
        }
    }
    if problems.is_empty() {
        Ok(out)
    } else {
        Err(problems)
    }
}

/// With PostgreSQL, migrations stay in the subset both engines read: the
/// static checks run on SQLite, and the runtime translates `INTEGER PRIMARY
/// KEY` and `INTEGER`. SQLite-only statements are refused here.
pub(crate) fn check_portable(migrations: &[Migration]) -> Result<(), Vec<WebDiagnostic>> {
    let mut problems = Vec::new();
    for m in migrations {
        let upper = m.sql.to_ascii_uppercase();
        for word in [
            "AUTOINCREMENT",
            "PRAGMA",
            "WITHOUT ROWID",
            "STRICT",
            "GLOB ",
        ] {
            if upper.contains(word) {
                problems.push(WebDiagnostic::web(
                    Some(m.file.clone()),
                    None,
                    format!(
                        "`{}` is SQLite only; with PostgreSQL a migration uses the portable subset (INTEGER PRIMARY KEY, INTEGER, TEXT, NOT NULL, DEFAULT, CHECK, UNIQUE, indexes)",
                        word.trim()
                    ),
                ));
            }
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

/// What a statement touches, from SQLite's authorizer while it is prepared.
#[derive(Debug, Default)]
struct Touched {
    created: Vec<String>,
    read: Vec<String>,
    written: Vec<String>,
}

fn watch(conn: &rusqlite::Connection) -> Arc<Mutex<Touched>> {
    let touched = Arc::new(Mutex::new(Touched::default()));
    let sink = touched.clone();
    let _ = conn.authorizer(Some(move |ctx: rusqlite::hooks::AuthContext<'_>| {
        use rusqlite::hooks::AuthAction as A;
        let mut t = sink.lock().unwrap_or_else(|e| e.into_inner());
        let own = |s: &str| s.to_owned();
        match ctx.action {
            A::CreateTable { table_name } => t.created.push(own(table_name)),
            A::Read { table_name, .. } => t.read.push(own(table_name)),
            A::Insert { table_name }
            | A::Delete { table_name }
            | A::Update { table_name, .. }
            | A::DropTable { table_name }
            | A::AlterTable { table_name, .. }
            | A::CreateIndex { table_name, .. }
            | A::DropIndex { table_name, .. }
            | A::CreateTrigger { table_name, .. }
            | A::DropTrigger { table_name, .. } => t.written.push(own(table_name)),
            _ => {}
        }
        rusqlite::hooks::Authorization::Allow
    }));
    touched
}

fn take(touched: &Arc<Mutex<Touched>>) -> Touched {
    std::mem::take(&mut *touched.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Tables of SQLite's own, never owned by a feature.
fn internal(table: &str) -> bool {
    table.starts_with("sqlite_")
}

/// The schema the migrations build, and the feature that owns each table.
pub(crate) struct Schema {
    conn: rusqlite::Connection,
    owners: BTreeMap<String, String>,
}

/// Applies the migrations to an in-memory database, statement by statement,
/// checking that each touches only tables its feature owns.
pub(crate) fn build_schema(migrations: &[Migration]) -> Result<Schema, Vec<WebDiagnostic>> {
    let conn = rusqlite::Connection::open_in_memory()
        .map_err(|e| vec![WebDiagnostic::web(None, None, format!("SQLite: {e}"))])?;
    let touched = watch(&conn);
    let mut owners: BTreeMap<String, String> = BTreeMap::new();
    let mut problems = Vec::new();
    for m in migrations {
        let bad = |message: String| WebDiagnostic::web(Some(m.file.clone()), None, message);
        if let Err(e) = conn.execute_batch(&m.sql) {
            problems.push(bad(format!("SQL: {e}")));
            break;
        }
        let t = take(&touched);
        for table in t.created {
            owners.insert(table, m.feature.clone());
        }
        for table in t.read.iter().chain(&t.written) {
            match owners.get(table) {
                Some(owner) if *owner != m.feature => problems.push(bad(format!(
                    "table `{table}` belongs to feature `{owner}`; a migration of `{}` cannot change it",
                    m.feature
                ))),
                _ => {}
            }
        }
    }
    if problems.is_empty() {
        Ok(Schema { conn, owners })
    } else {
        Err(problems)
    }
}

/// One database call found in the code.
pub(crate) struct Call<'a> {
    pub(crate) op: &'a str,
    pub(crate) sql: &'a str,
    values: usize,
    ty: &'a Type,
}

pub(crate) fn calls(function: &irq_hir::Function) -> Vec<Call<'_>> {
    let mut out = Vec::new();
    irq_hir::visit_expressions(function, &mut |e| {
        if let ExpressionKind::Intrinsic { name, args, .. } = &e.kind
            && irq_ast::DB_INTRINSICS.contains(&name.as_str())
            && let ExpressionKind::String(sql) = &args[1].kind
        {
            out.push(Call {
                op: name,
                sql,
                // `query_page` lowers as `db, sql, number, size, values...`.
                values: args.len() - if name == "query_page" { 4 } else { 2 },
                ty: &e.ty,
            });
        }
    });
    out
}

/// The row type a query call produces.
fn row_type<'t>(op: &str, ty: &'t Type) -> &'t Type {
    match (op, ty) {
        ("query", Type::List(row)) | ("query_opt", Type::Opt(row)) => row,
        _ => ty,
    }
}

/// The fields of struct `name` seen from `module`, unless it is a typed ID
/// (one scalar field, read from one column).
fn row_fields<'m>(
    modules: &'m [Module],
    module: &'m Module,
    name: &str,
) -> Option<&'m [(String, Type)]> {
    let (owner, local) = match name.split_once('.') {
        Some((m, local)) => (modules.iter().find(|x| x.name == m)?, local),
        None => (module, name),
    };
    let def = owner.structs.iter().find(|s| s.name == local)?;
    let typed_id = def.fields.len() == 1
        && matches!(
            def.fields[0].1,
            Type::I32 | Type::I64 | Type::U32 | Type::U64 | Type::Bool | Type::Str
        );
    (!typed_id).then_some(def.fields.as_slice())
}

/// Whether a column declared `decl` can hold the IRQ type `ty`; unknown
/// declarations (and expressions, which have none) are not judged.
fn column_fits(decl: Option<&str>, ty: &Type) -> bool {
    let Some(decl) = decl.map(str::to_ascii_uppercase) else {
        return true;
    };
    let base = match ty {
        Type::Opt(inner) => inner.as_ref(),
        other => other,
    };
    let integer = decl.contains("INT");
    let text = decl.contains("CHAR") || decl.contains("CLOB") || decl.contains("TEXT");
    match base {
        Type::I32 | Type::I64 | Type::U32 | Type::U64 | Type::Bool => !text,
        Type::Str | Type::Dec => !integer,
        Type::F64 => !text,
        _ => true,
    }
}

/// The line of the first SQL literal in `file` that starts like `sql`.
pub(crate) fn line_of(root: &Path, file: &Path, sql: &str) -> Option<usize> {
    let text = std::fs::read_to_string(root.join(file)).ok()?;
    let head: String = sql.chars().take(40).collect();
    let head = head.replace('\\', "\\\\").replace('"', "\\\"");
    text.lines()
        .position(|l| l.contains(&format!("\"{head}")))
        .map(|i| i + 1)
}

/// Checks every SQL literal of the app against the schema.
pub(crate) fn check_sql(app: &WebApp, modules: &[Module], schema: &Schema) -> Vec<WebDiagnostic> {
    let touched = watch(&schema.conn);
    let mut problems = Vec::new();
    for (index, feature) in app.features.iter().enumerate() {
        let module = &modules[index];
        for function in &module.functions {
            let file: PathBuf = feature
                .origins
                .get(&function.name)
                .cloned()
                .unwrap_or_else(|| Path::new("app").join(&feature.name));
            for call in calls(function) {
                let line = line_of(&app.root, &file, call.sql);
                let mut bad = |m: String| {
                    problems.push(WebDiagnostic::web(Some(file.clone()), line, m));
                };
                // A page adds `LIMIT ? OFFSET ?` itself, after the order the
                // SQL gives: without `ORDER BY` pages could repeat or skip rows.
                let paged = call.op == "query_page";
                if paged {
                    let words: Vec<String> = call
                        .sql
                        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                        .map(str::to_ascii_uppercase)
                        .collect();
                    let order = words.windows(2).any(|w| w[0] == "ORDER" && w[1] == "BY");
                    if !order {
                        bad("`query_page` needs `ORDER BY` (on a unique column last, such as `id`), so pages do not repeat or skip rows".into());
                        continue;
                    }
                    if words.iter().any(|w| w == "LIMIT" || w == "OFFSET") {
                        bad("`query_page` adds `LIMIT` and `OFFSET` itself from the page number and size; remove them".into());
                        continue;
                    }
                }
                let sql = if paged {
                    format!("{} LIMIT ? OFFSET ?", call.sql)
                } else {
                    call.sql.to_owned()
                };
                take(&touched);
                let stmt = match schema.conn.prepare(&sql) {
                    Ok(stmt) => stmt,
                    Err(e) => {
                        bad(format!("SQL: {e}"));
                        continue;
                    }
                };
                let t = take(&touched);
                for table in t.read.iter().chain(&t.written) {
                    if internal(table) {
                        continue;
                    }
                    match schema.owners.get(table) {
                        Some(owner) if *owner == feature.name => {}
                        Some(owner) => bad(format!(
                            "table `{table}` belongs to feature `{owner}`; call a public function of `{owner}` instead"
                        )),
                        None => bad(format!(
                            "table `{table}` is not created by a migration; create it in db/migrations/"
                        )),
                    }
                }
                let added = if paged { 2 } else { 0 };
                if stmt.parameter_count() != call.values + added {
                    bad(format!(
                        "the SQL has {} `?` but {} value(s) are given",
                        stmt.parameter_count() - added,
                        call.values
                    ));
                }
                let reads = irq_ast::is_db_query(call.op);
                if reads && !stmt.readonly() {
                    bad(format!(
                        "`{}` only reads; use `execute` or `insert` to change data",
                        call.op
                    ));
                    continue;
                }
                if !reads && stmt.readonly() {
                    bad(format!("`{}` changes data; use `query` to read", call.op));
                    continue;
                }
                if call.op == "insert"
                    && !call
                        .sql
                        .trim_start()
                        .to_ascii_uppercase()
                        .starts_with("INSERT")
                {
                    bad("`insert` runs an INSERT and returns the new id; use `execute` for other changes".into());
                }
                if !reads {
                    continue;
                }
                let columns = stmt.columns();
                let names: Vec<&str> = columns.iter().map(|c| c.name()).collect();
                let page = paged
                    .then(|| irq_interp::page_row(modules, module, call.ty))
                    .flatten();
                let (row, module) = match &page {
                    Some((row, at)) => (row, *at),
                    None => (row_type(call.op, call.ty), module),
                };
                match row {
                    Type::Struct(name, _) if row_fields(modules, module, name).is_some() => {
                        let fields = row_fields(modules, module, name).unwrap_or_default();
                        let shown = crate::unmangle(name);
                        for (field, ty) in fields {
                            match columns.iter().find(|c| c.name() == field) {
                                None => bad(format!(
                                    "`{shown}.{field}` has no column `{field}` in the result ({}); name it with `AS {field}`",
                                    names.join(", ")
                                )),
                                Some(c) if !column_fits(c.decl_type(), ty) => bad(format!(
                                    "column `{field}` is declared {} but `{shown}.{field}` is {}",
                                    c.decl_type().unwrap_or_default(),
                                    irq_type_name(ty)
                                )),
                                Some(_) => {}
                            }
                        }
                        for name in &names {
                            if !fields.iter().any(|(f, _)| f == name) {
                                bad(format!(
                                    "the result has column `{name}`, which `{shown}` has no field for"
                                ));
                            }
                        }
                    }
                    one => {
                        if names.len() != 1 {
                            bad(format!(
                                "a row of `{}` is one column, but the result has {}: {}",
                                irq_type_name(one),
                                names.len(),
                                names.join(", ")
                            ));
                        } else if !column_fits(columns[0].decl_type(), one) {
                            bad(format!(
                                "column `{}` is declared {} but the row is {}",
                                names[0],
                                columns[0].decl_type().unwrap_or_default(),
                                irq_type_name(one)
                            ));
                        }
                    }
                }
            }
        }
    }
    problems
}

/// An HIR type as IRQ writes it.
fn irq_type_name(ty: &Type) -> String {
    match ty {
        Type::Unit => "()".into(),
        Type::I32 => "i32".into(),
        Type::I64 => "i64".into(),
        Type::U32 => "u32".into(),
        Type::U64 => "u64".into(),
        Type::Bool => "bool".into(),
        Type::Str => "str".into(),
        Type::Dec => "dec".into(),
        Type::F64 => "f64".into(),
        Type::Opt(inner) => format!("opt<{}>", irq_type_name(inner)),
        Type::List(inner) => format!("list<{}>", irq_type_name(inner)),
        Type::Struct(name, _) | Type::Enum(name, _) => crate::unmangle(name),
        other => format!("{other:?}"),
    }
}

/// One column of a table, as the migrations declare it.
pub(crate) struct Column {
    pub(crate) name: String,
    pub(crate) decl: String,
    pub(crate) nullable: bool,
    pub(crate) key: bool,
}

impl Schema {
    /// Every table the migrations create, with its owning feature and columns.
    pub(crate) fn tables(&self) -> Vec<(String, String, Vec<Column>)> {
        let mut out = Vec::new();
        for (table, feature) in &self.owners {
            if !table.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                continue;
            }
            let Ok(mut statement) = self.conn.prepare(&format!(
                "SELECT name, type, \"notnull\", pk FROM pragma_table_info('{table}')"
            )) else {
                continue;
            };
            let Ok(rows) = statement.query_map([], |r| {
                Ok(Column {
                    name: r.get(0)?,
                    decl: r.get::<_, String>(1)?.to_ascii_uppercase(),
                    nullable: r.get::<_, i64>(2)? == 0,
                    key: r.get::<_, i64>(3)? > 0,
                })
            }) else {
                continue;
            };
            let columns: Vec<Column> = rows.filter_map(Result::ok).collect();
            if !columns.is_empty() {
                out.push((table.clone(), feature.clone(), columns));
            }
        }
        out
    }
}

/// The schema of the app at `root`, for scaffolding.
pub(crate) fn schema_of(app: &WebApp) -> Result<Schema, Vec<WebDiagnostic>> {
    build_schema(&app.migrations)
}
