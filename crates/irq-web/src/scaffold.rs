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
