//! The app's `static/` folder: stylesheets, scripts, images and fonts, served
//! as they are at `/static/<path>`.
//!
//! What is checked, so a mistake fails `irq web check` and not a browser:
//! - only known file types (by extension), each with a fixed `Content-Type`;
//! - names of letters, digits, `-`, `_` and `.`, nothing hidden (`.env`), no
//!   links that lead out of the folder;
//! - at most 5 MiB a file and 50 MiB in all: they are held in memory, and a
//!   built server carries them inside its binary;
//! - every `stylesheet(...)` and `script(...)` names a file that exists.

use crate::{WebApp, WebDiagnostic, database};
use std::path::{Path, PathBuf};

const MAX_FILE: u64 = 5 * 1024 * 1024;
const MAX_TOTAL: u64 = 50 * 1024 * 1024;

/// One file of `static/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StaticFile {
    /// `/static/css/site.css`
    pub url: String,
    /// `static/css/site.css`, relative to the app.
    pub file: PathBuf,
    pub content_type: &'static str,
}

/// The `Content-Type` of a file type the server sends.
pub fn content_type(extension: &str) -> Option<&'static str> {
    Some(match extension {
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "wasm" => "application/wasm",
        "woff" => "font/woff",
        "txt" => "text/plain; charset=utf-8",
        "pdf" => "application/pdf",
        _ => return None,
    })
}

/// Reads `static/` (no folder: no files).
pub(crate) fn load(root: &Path) -> Result<Vec<StaticFile>, Vec<WebDiagnostic>> {
    let dir = root.join("static");
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    let mut problems = Vec::new();
    let mut total = 0;
    walk(
        root,
        Path::new("static"),
        &mut files,
        &mut problems,
        &mut total,
    );
    files.sort_by(|a: &StaticFile, b| a.url.cmp(&b.url));
    if total > MAX_TOTAL {
        problems.push(WebDiagnostic::web(
            Some("static".into()),
            None,
            format!(
                "static/ holds {total} bytes; the most is {MAX_TOTAL} (50 MiB). Serve large media from elsewhere"
            ),
        ));
    }
    if problems.is_empty() {
        Ok(files)
    } else {
        Err(problems)
    }
}

fn walk(
    root: &Path,
    relative: &Path,
    files: &mut Vec<StaticFile>,
    problems: &mut Vec<WebDiagnostic>,
    total: &mut u64,
) {
    let Ok(entries) = std::fs::read_dir(root.join(relative)) else {
        problems.push(WebDiagnostic::web(
            Some(relative.to_owned()),
            None,
            "cannot read this folder".into(),
        ));
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = relative.join(&name);
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name_ok = !name.starts_with('.')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        if !name_ok {
            problems.push(WebDiagnostic::web(
                Some(path),
                None,
                "a static file's name uses letters, digits, `-`, `_` and `.`, and does not start with `.`".into(),
            ));
            continue;
        }
        if kind.is_symlink() {
            problems.push(WebDiagnostic::web(
                Some(path),
                None,
                "static/ holds files, not links: a link could lead out of the folder".into(),
            ));
        } else if kind.is_dir() {
            walk(root, &path, files, problems, total);
        } else {
            let extension = Path::new(&name)
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            // An error page: `static/errors/404.html`, shown to a browser
            // for that status (see `__rt_error_page`). No other HTML: pages
            // come from routes.
            let error_page = extension == "html"
                && relative == Path::new("static/errors")
                && name
                    .strip_suffix(".html")
                    .and_then(|s| s.parse::<u16>().ok())
                    .is_some_and(|status| (400..600).contains(&status));
            if extension == "html" && !error_page {
                problems.push(WebDiagnostic::web(
                    Some(path),
                    None,
                    "an .html file in static/ is an error page, static/errors/<status>.html with a status from 400 to 599; other pages are routes".into(),
                ));
                continue;
            }
            let content_type = if error_page {
                Some("text/html; charset=utf-8")
            } else {
                content_type(&extension)
            };
            let Some(content_type) = content_type else {
                problems.push(WebDiagnostic::web(
                    Some(path),
                    None,
                    format!(
                        "`.{extension}` is not a static file type; the types are css, js, mjs, png, jpg, jpeg, gif, webp, avif, svg, ico, woff2, woff, txt and pdf (and static/errors/<status>.html)"
                    ),
                ));
                continue;
            };
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if size > MAX_FILE {
                problems.push(WebDiagnostic::web(
                    Some(path),
                    None,
                    format!("{size} bytes; a static file is at most {MAX_FILE} (5 MiB)"),
                ));
                continue;
            }
            *total += size;
            let url = format!(
                "/{}",
                path.components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/")
            );
            files.push(StaticFile {
                url,
                file: path,
                content_type,
            });
        }
    }
}

/// Every `stylesheet("/static/...")` and `script("/static/...")` names a file
/// that exists.
pub(crate) fn check_references(app: &WebApp, modules: &[irq_hir::Module]) -> Vec<WebDiagnostic> {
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
                    && (name == "stylesheet" || name == "script")
                    && let irq_hir::ExpressionKind::String(url) = &args[0].kind
                    && !app.statics.iter().any(|s| &s.url == url)
                {
                    problems.push(WebDiagnostic::web(
                        Some(file.clone()),
                        database::line_of(&app.root, &file, url),
                        format!(
                            "{url} is not a file of static/: add {}",
                            url.trim_start_matches('/')
                        ),
                    ));
                }
            });
        }
    }
    problems
}

/// A file for the servers' table: its URL, `Content-Type` and bytes.
pub(crate) type Served = (String, &'static str, Vec<u8>);

/// The files with their bytes, for the servers' table.
pub(crate) fn read_all(app: &WebApp) -> Result<Vec<Served>, String> {
    app.statics
        .iter()
        .map(|s| {
            std::fs::read(app.root.join(&s.file))
                .map(|bytes| (s.url.clone(), s.content_type, bytes))
                .map_err(|e| format!("{}: {e}", s.file.display()))
        })
        .collect()
}
