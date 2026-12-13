//! `irq web new` and `irq web add`: files in the right place with the right
//! shape, so a person or an AI never invents the layout. Every template passes
//! `irq web check` as generated, and nothing that exists is overwritten.

use crate::{METHODS, SHARED, is_ident, segments_of};
use std::path::{Path, PathBuf};

fn write_new(
    root: &Path,
    relative: &Path,
    text: &str,
    made: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let full = root.join(relative);
    if full.exists() {
        return Err(format!("{} already exists", relative.display()));
    }
    if let Some(parent) = full.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    std::fs::write(&full, text).map_err(|e| format!("{}: {e}", relative.display()))?;
    made.push(relative.to_owned());
    Ok(())
}

/// `order_items` -> `OrderItems`.
fn pascal(name: &str) -> String {
    name.split('_')
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                .unwrap_or_default()
        })
        .collect()
}

/// `irq web new <dir>`: an app with `irq.toml` and a `/health` route.
pub fn new_app(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let name = dir
        .file_name()
        .map(|n| n.to_string_lossy().replace('-', "_").to_ascii_lowercase())
        .unwrap_or_default();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(format!(
            "`{}`: name the folder with letters, digits, `-` or `_` (it becomes the app's name)",
            dir.display()
        ));
    }
    if dir.exists()
        && std::fs::read_dir(dir)
            .map(|mut d| d.next().is_some())
            .unwrap_or(true)
    {
        return Err(format!("{} exists and is not empty", dir.display()));
    }
    let mut made = Vec::new();
    write_new(
        dir,
        Path::new("irq.toml"),
        &format!("[package]\nname = \"{name}\"\n\n[web]\nport = 8080\n"),
        &mut made,
    )?;
    write_new(dir, Path::new(".gitignore"), "/target\n", &mut made)?;
    write_new(
        dir,
        Path::new("app/root/model.irq"),
        "pub struct Health\n  status: str\n",
        &mut made,
    )?;
    write_new(
        dir,
        Path::new("app/root/routes/health.irq"),
        "# GET /health\npub fn get() -> Health\n  auth: none\n  body:\n    return Health(status: \"ok\")\n",
        &mut made,
    )?;
    write_new(
        dir,
        Path::new("app/root/routes/index.irq"),
        &format!(
            "# GET /: the home page. Its look is static/site.css.\npub fn get() -> Html\n  auth: none\n  body:\n    let heading: Html = element(\"h1\", {{}}, [text({name:?})])\n    return page({name:?}, [stylesheet(\"/static/site.css\"), element(\"main\", {{}}, [heading])])\n"
        ),
        &mut made,
    )?;
    write_new(
        dir,
        Path::new("static/site.css"),
        "/* Served at /static/site.css. Pages link it with stylesheet(\"/static/site.css\"). */\nbody { margin: 0; font: 16px/1.5 system-ui, sans-serif; }\nmain { max-width: 40rem; margin: 2rem auto; padding: 0 1rem; }\n",
        &mut made,
    )?;
    write_new(
        dir,
        Path::new("app/root/tests.http.toml"),
        "# HTTP cases, run by `irq web test`.\n[[case]]\nname = \"the app is healthy\"\nrequest = { method = \"GET\", path = \"/health\" }\nexpect = { status = 200, body = { status = \"ok\" } }\n\n[[case]]\nname = \"the home page is served\"\nrequest = { method = \"GET\", path = \"/\" }\nexpect = { status = 200 }\n",
        &mut made,
    )?;
    Ok(made)
}

/// `irq web add feature <name>`: model, service and an index route.
pub fn add_feature(root: &Path, name: &str) -> Result<Vec<PathBuf>, String> {
    if !root.join("irq.toml").is_file() {
        return Err(format!(
            "{} has no irq.toml; create an app with `irq web new`",
            root.display()
        ));
    }
    if !is_ident(name) || name == "root" {
        return Err(format!(
            "`{name}`: a feature name is snake_case (lowercase, digits, `_`) and not `root`"
        ));
    }
    let dir = Path::new("app").join(name);
    if root.join(&dir).exists() {
        return Err(format!("{} already exists", dir.display()));
    }
    let mut made = Vec::new();
    if name == SHARED {
        write_new(
            root,
            &dir.join("model.irq"),
            "# Pure types and rules that any feature may use: no capabilities, no effects,\n# no `use`. Features write `use shared`, then `shared.clamp(...)`.\npub fn clamp(value: i64, low: i64, high: i64) -> i64\n  requires: low <= high\n  body:\n    if value < low:\n      return low\n    if value > high:\n      return high\n    return value\n",
            &mut made,
        )?;
        return Ok(made);
    }
    let info = format!("{}Info", pascal(name));
    let url = format!("/{}", name.replace('_', "-"));
    write_new(
        root,
        &dir.join("model.irq"),
        &format!(
            "# The types and pure rules of `{name}`.\npub struct {info}\n  name: str\n  count: u64\n"
        ),
        &mut made,
    )?;
    write_new(
        root,
        &dir.join("service.irq"),
        &format!(
            "# The operations of `{name}`: they combine the rules in model.irq.\npub fn info() -> {info}\n  body:\n    return {info}(name: \"{name}\", count: 0)\n"
        ),
        &mut made,
    )?;
    write_new(
        root,
        &dir.join("routes/index.irq"),
        &format!("# GET {url}\npub fn get() -> {info}\n  auth: none\n  body:\n    return info()\n"),
        &mut made,
    )?;
    write_new(
        root,
        &dir.join("tests.http.toml"),
        &format!(
            "# HTTP cases for {url}, run by `irq web test`.\n[[case]]\nname = \"{url} answers\"\nrequest = {{ method = \"GET\", path = \"{url}\" }}\nexpect = {{ status = 200, body = {{ name = \"{name}\" }} }}\n"
        ),
        &mut made,
    )?;
    Ok(made)
}

/// `irq web add route <feature>/<path> [method]`: a route file, or one more
/// method in an existing one.
pub fn add_route(root: &Path, spec: &str, method: &str) -> Result<Vec<PathBuf>, String> {
    let method = method.to_ascii_lowercase();
    if !METHODS.contains(&method.as_str()) {
        return Err(format!(
            "`{method}`: the method is get, post, put, patch or delete"
        ));
    }
    let (feature, rest) = spec.split_once('/').unwrap_or((spec, ""));
    let feature_dir = Path::new("app").join(feature);
    if feature == SHARED || !root.join(&feature_dir).is_dir() {
        return Err(format!(
            "no feature `{feature}` (create it with `irq web add feature {feature}`)"
        ));
    }
    let under = if rest.trim_matches('/').is_empty() {
        PathBuf::from("index.irq")
    } else {
        PathBuf::from(format!("{}.irq", rest.trim_matches('/')))
    };
    let segments = segments_of(&under)?;
    let relative = feature_dir.join("routes").join(&under);
    let mut url = if feature == "root" {
        String::new()
    } else {
        format!("/{}", feature.replace('_', "-"))
    };
    for s in &segments {
        match s {
            Ok(lit) => url.push_str(&format!("/{lit}")),
            Err(param) => url.push_str(&format!("/:{param}")),
        }
    }
    if url.is_empty() {
        url.push('/');
    }
    let params: Vec<&String> = segments.iter().filter_map(|s| s.as_ref().err()).collect();
    let has_body = matches!(method.as_str(), "post" | "put" | "patch");
    let full = root.join(&relative);
    let existing = std::fs::read_to_string(&full).ok();
    let declared = |kind: &str| {
        existing.as_deref().is_some_and(|t| {
            t.lines().any(|l| {
                l.trim() == format!("pub struct {kind}") || l.trim() == format!("struct {kind}")
            })
        })
    };
    if let Some(text) = &existing
        && text
            .lines()
            .any(|l| l.starts_with(&format!("pub fn {method}(")))
    {
        return Err(format!(
            "{} already answers {}",
            relative.display(),
            method.to_uppercase()
        ));
    }
    let mut out = String::new();
    if !params.is_empty() && !declared("Path") {
        out.push_str("pub struct Path\n");
        for p in &params {
            let ty = if *p == "id" || p.ends_with("_id") {
                "i64"
            } else {
                "str"
            };
            out.push_str(&format!("  {p}: {ty}\n"));
        }
        out.push('\n');
    }
    if has_body && !declared("Payload") {
        out.push_str("# The JSON body. Every field is required unless it is `opt<...>`.\npub struct Payload\n  value: str\n\n");
    }
    let mut args = Vec::new();
    if !params.is_empty() {
        args.push("path: Path");
    }
    if has_body {
        args.push("payload: Payload");
    }
    let upper = method.to_uppercase();
    let function = if method == "delete" {
        format!(
            "# {upper} {url}: 204 when it returns `()`.\npub fn {method}({}) -> ()\n  auth: user\n  body:\n    return ()\n",
            args.join(", ")
        )
    } else {
        format!(
            "# {upper} {url} (signed-in users only; write `auth: none` to make it public)\npub fn {method}({}) -> str\n  auth: user\n  body:\n    return \"{upper} {url}\"\n",
            args.join(", ")
        )
    };
    out.push_str(&function);
    match existing {
        None => {
            let mut made = Vec::new();
            write_new(root, &relative, &out, &mut made)?;
            Ok(made)
        }
        Some(text) => {
            let joined = format!("{}\n\n{out}", text.trim_end());
            std::fs::write(&full, joined).map_err(|e| format!("{}: {e}", relative.display()))?;
            Ok(vec![relative])
        }
    }
}

/// Words a generated field may not be named.
const RESERVED: &[&str] = &[
    "and", "as", "break", "continue", "else", "enum", "err", "false", "fn", "for", "if", "in",
    "let", "match", "mut", "none", "not", "ok", "or", "pass", "pub", "return", "some", "struct",
    "test", "true", "try", "type", "use", "while",
];

/// Parts of a column name that mark it as secret: never shown by the admin.
const SECRET: &[&str] = &["password", "hash", "token", "secret", "salt", "key"];

/// The IRQ type of a column, when the admin can show it.
fn admin_type(column: &crate::database::Column) -> Option<String> {
    let base = if column.decl.contains("INT") {
        "i64"
    } else if column.decl.contains("TEXT")
        || column.decl.contains("CHAR")
        || column.decl.contains("CLOB")
    {
        "str"
    } else {
        return None;
    };
    Some(if column.nullable && !column.key {
        format!("opt<{base}>")
    } else {
        base.to_owned()
    })
}

/// `irq web add admin <app>`: one read-only page per table, for `role(admin)`,
/// in the feature that owns the table (a feature's SQL reads only its own
/// tables). Returns the files made and their URLs.
pub fn add_admin(root: &Path) -> Result<(Vec<PathBuf>, Vec<String>), String> {
    let app = crate::load(root).map_err(|problems| {
        let first = problems
            .first()
            .map_or_else(String::new, |p| p.message.clone());
        format!("the app does not pass `irq web check` yet: {first}")
    })?;
    let schema = crate::database::schema_of(&app).map_err(|problems| {
        problems
            .first()
            .map_or_else(String::new, |p| p.message.clone())
    })?;
    let tables = schema.tables();
    if tables.is_empty() {
        return Err("no tables: the admin shows the tables that db/migrations/ create".into());
    }
    for (table, feature, _) in &tables {
        let file = Path::new("app")
            .join(feature)
            .join("routes/admin")
            .join(format!("{}.irq", table.replace('_', "-")));
        if root.join(&file).exists() {
            return Err(format!("{} already exists", file.display()));
        }
    }
    let mut made = Vec::new();
    let mut urls = Vec::new();
    for (table, feature, columns) in tables {
        let shown: Vec<(String, String)> = columns
            .iter()
            .filter(|c| {
                is_ident(&c.name)
                    && !RESERVED.contains(&c.name.as_str())
                    && !SECRET.iter().any(|s| c.name.contains(s))
            })
            .filter_map(|c| admin_type(c).map(|t| (c.name.clone(), t)))
            .collect();
        if shown.is_empty() {
            continue;
        }
        let order = columns
            .iter()
            .find(|c| c.key)
            .map_or_else(|| shown[0].0.clone(), |c| c.name.clone());
        let order = if is_ident(&order) {
            order
        } else {
            shown[0].0.clone()
        };
        let slug = table.replace('_', "-");
        let url = if feature == "root" {
            format!("/admin/{slug}")
        } else {
            format!("/{}/admin/{slug}", feature.replace('_', "-"))
        };
        let kind = pascal(&table);
        let mut types = format!(
            "\n# The rows of table `{table}` that {url} shows (made by `irq web add admin`).\n\
             pub struct {kind}AdminRow\n"
        );
        for (name, ty) in &shown {
            types += &format!("  {name}: {ty}\n");
        }
        types += &format!(
            "\npub struct {kind}AdminPage\n  items: list<{kind}AdminRow>\n  number: u64\n  more: bool\n"
        );
        let mut text = format!(
            "# GET {url}?number=N: the rows of table `{table}`, 50 a page, for an admin.\n\
             # Made by `irq web add admin`; edit it freely. Columns whose names look\n\
             # secret (password, hash, token, secret, salt, key) are left out; the row\n\
             # types are in model.irq.\n\
             pub struct Query\n  number: opt<u64>\n\n\
             pub fn get(query: Query, db: Db) -> Html | err(DbError)\n  auth: role(admin)\n  reads: db\n  body:\n\
             \x20   let mut number: u64 = 0\n    match query.number:\n      some(n):\n        number = n\n      none:\n        pass\n"
        );
        let names: Vec<&str> = shown.iter().map(|(n, _)| n.as_str()).collect();
        text += &format!(
            "    let found: {kind}AdminPage = try query_page(db, \"SELECT {} FROM {table} ORDER BY {order}\", [], number, 50)\n",
            names.join(", ")
        );
        let heads: Vec<String> = names
            .iter()
            .map(|n| format!("element(\"th\", {{}}, [text(\"{n}\")])"))
            .collect();
        text += &format!(
            "    let head: Html = element(\"tr\", {{}}, [{}])\n    let mut rows: list<Html> = [head]\n    for r in found.items:\n",
            heads.join(", ")
        );
        let mut cells = Vec::new();
        for (name, ty) in &shown {
            let shown_value = |v: &str| {
                if ty.contains("str") {
                    v.to_owned()
                } else {
                    format!("to_str({v})")
                }
            };
            if ty.starts_with("opt<") {
                text += &format!(
                    "      let mut shown_{name}: str = \"\"\n      match r.{name}:\n        some(v):\n          shown_{name} = {}\n        none:\n          pass\n",
                    shown_value("v")
                );
                cells.push(format!("element(\"td\", {{}}, [text(shown_{name})])"));
            } else {
                cells.push(format!(
                    "element(\"td\", {{}}, [text({})])",
                    shown_value(&format!("r.{name}"))
                ));
            }
        }
        text += &format!(
            "      rows = push(rows, element(\"tr\", {{}}, [{}]))\n",
            cells.join(", ")
        );
        text += &format!(
            "    let mut links: list<Html> = []\n    if number > 0:\n      links = push(links, element(\"a\", {{\"href\": \"?number=\" + to_str(number - 1)}}, [text(\"previous\")]))\n    if found.more:\n      links = push(links, element(\"a\", {{\"href\": \"?number=\" + to_str(number + 1)}}, [text(\"next\")]))\n\
             \x20   return ok(page(\"Admin: {table}\", [element(\"h1\", {{}}, [text(\"{table}\")]), element(\"table\", {{}}, rows), element(\"nav\", {{}}, links)]))\n"
        );
        let path = Path::new("app").join(&feature).join("routes").join("admin");
        write_new(root, &path.join(format!("{slug}.irq")), &text, &mut made)?;
        let model = Path::new("app").join(&feature).join("model.irq");
        let before = std::fs::read_to_string(root.join(&model)).unwrap_or_default();
        std::fs::write(root.join(&model), before + &types)
            .map_err(|e| format!("{}: {e}", model.display()))?;
        if !made.contains(&model) {
            made.push(model);
        }
        urls.push(url);
    }
    if made.is_empty() {
        return Err("no table has a column the admin can show (INTEGER or TEXT)".into());
    }
    Ok((made, urls))
}
