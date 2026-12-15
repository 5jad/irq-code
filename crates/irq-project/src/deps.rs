//! Dependencies: other IRQ packages, from git at a pinned commit or from a
//! local folder.
//!
//! ```toml
//! [dependencies]
//! textutil = { git = "https://github.com/someone/textutil.git", rev = "<40 hex>", allow = [] }
//! client = { path = "../client", allow = ["http", "clock"] }
//! ```
//!
//! - `rev` is a full commit hash: a branch or tag could move, a commit cannot.
//! - `irq fetch` downloads git packages into `.irq/deps/<name>-<rev>/` and
//!   writes `irq.lock` with a SHA-256 of each package's manifest and sources.
//!   Loading a project never touches the network; it fails when a package is
//!   missing or its files no longer match the lock.
//! - `allow` lists the capabilities the package may take as parameters (`http`,
//!   `dir`, `db`, ...). Capabilities only reach code as arguments, so a package
//!   whose functions ask for no capability cannot touch files, the network or
//!   anything else, whatever it calls. One that asks for a capability not in
//!   `allow` is an error at load time, before anything runs.
//! - A dependency may not have dependencies of its own (not yet).

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use sha2::{Digest, Sha256};

use crate::{ProjectError, ProjectManifest, error, valid_identifier};

pub const LOCK_FILE: &str = "irq.lock";
/// Where `irq fetch` puts git packages, relative to the project root.
pub const DEPS_DIR: &str = ".irq/deps";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Git { url: String, rev: String },
    Path(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    pub name: String,
    pub source: Source,
    /// Capability names the package may take as parameters (`http`, `dir`, ...).
    pub allow: Vec<String>,
}

/// One git package in `irq.lock`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locked {
    pub name: String,
    pub git: String,
    pub rev: String,
    pub sha256: String,
}

/// The name a capability type has in `allow`: `Http` is `http`,
/// `CurrentUser` is `current_user`.
pub fn capability_name(ty: &str) -> String {
    let mut name = String::new();
    for (i, c) in ty.chars().enumerate() {
        if c.is_ascii_uppercase() && i > 0 {
            name.push('_');
        }
        name.push(c.to_ascii_lowercase());
    }
    name
}

fn manifest_error(message: impl Into<String>) -> ProjectError {
    error("IRQ-PROJECT-MANIFEST", message)
}

/// Splits `a = 1, b = [2, 3]` at the commas outside brackets and quotes.
fn split_top_level(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut quoted, mut start) = (0usize, false, 0usize);
    for (i, c) in text.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '[' if !quoted => depth += 1,
            ']' if !quoted => depth = depth.saturating_sub(1),
            ',' if !quoted && depth == 0 => {
                parts.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

pub(crate) fn parse_quoted_list(value: &str, what: &str) -> Result<Vec<String>, ProjectError> {
    let inner = value
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or_else(|| {
            manifest_error(format!(
                "{what} must be a single-line array of quoted strings"
            ))
        })?;
    let mut items = Vec::new();
    for part in inner.split(',') {
        let item = part.trim();
        if item.is_empty() {
            continue;
        }
        let text = crate::parse_quoted(item).ok_or_else(|| {
            manifest_error(format!(
                "{what}: entries must be quoted strings without escapes"
            ))
        })?;
        items.push(text.to_owned());
    }
    Ok(items)
}

/// `name = { git = "...", rev = "...", allow = [...] }` or `{ path = "...", allow = [...] }`.
pub(crate) fn parse_dependency(name: &str, value: &str) -> Result<Dependency, ProjectError> {
    if !valid_identifier(name) {
        return Err(manifest_error(format!(
            "dependency name `{name}` must be an ASCII identifier"
        )));
    }
    let inner = value
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .ok_or_else(|| {
            manifest_error(format!(
                "dependency `{name}` must be an inline table: {{ git = \"...\", rev = \"...\", allow = [] }}"
            ))
        })?;
    let (mut git, mut rev, mut path, mut allow) = (None, None, None, None);
    for part in split_top_level(inner) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (key, field) = part
            .split_once('=')
            .ok_or_else(|| manifest_error(format!("dependency `{name}`: expected key = value")))?;
        let (key, field) = (key.trim(), field.trim());
        let quoted = || {
            crate::parse_quoted(field)
                .map(str::to_owned)
                .ok_or_else(|| {
                    manifest_error(format!(
                        "dependency `{name}`: `{key}` must be a quoted string"
                    ))
                })
        };
        let slot_taken = match key {
            "git" => git.replace(quoted()?).is_some(),
            "rev" => rev.replace(quoted()?).is_some(),
            "path" => path.replace(quoted()?).is_some(),
            "allow" => allow
                .replace(parse_quoted_list(
                    field,
                    &format!("dependency `{name}`: allow"),
                )?)
                .is_some(),
            _ => {
                return Err(manifest_error(format!(
                    "dependency `{name}`: unknown key `{key}` (git, rev, path, allow)"
                )));
            }
        };
        if slot_taken {
            return Err(manifest_error(format!(
                "dependency `{name}`: duplicate `{key}`"
            )));
        }
    }
    let allow = allow.ok_or_else(|| {
        manifest_error(format!(
            "dependency `{name}` needs `allow`: the capabilities it may use, `allow = []` for none"
        ))
    })?;
    let known: Vec<String> = irq_ast::CAPABILITIES
        .iter()
        .map(|c| capability_name(c))
        .collect();
    for cap in &allow {
        if !known.contains(cap) {
            return Err(manifest_error(format!(
                "dependency `{name}`: `{cap}` is not a capability ({})",
                known.join(", ")
            )));
        }
    }
    let source = match (git, rev, path) {
        (Some(url), Some(rev), None) => {
            let scheme_ok = url.starts_with("https://") || url.starts_with("file://");
            if !scheme_ok || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
                return Err(manifest_error(format!(
                    "dependency `{name}`: `git` must be an https:// (or file://) URL"
                )));
            }
            if rev.len() != 40 || !rev.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')) {
                return Err(manifest_error(format!(
                    "dependency `{name}`: `rev` must be a full commit hash (40 lowercase hex digits); a branch or tag can move"
                )));
            }
            Source::Git { url, rev }
        }
        (None, None, Some(path)) => {
            let path = PathBuf::from(path);
            if path.as_os_str().is_empty() || path.is_absolute() || path.has_root() {
                return Err(manifest_error(format!(
                    "dependency `{name}`: `path` must be relative to this irq.toml"
                )));
            }
            Source::Path(path)
        }
        (Some(_), None, None) => {
            return Err(manifest_error(format!(
                "dependency `{name}` needs `rev`, the full commit hash to use"
            )));
        }
        _ => {
            return Err(manifest_error(format!(
                "dependency `{name}` needs either `git` and `rev`, or `path`"
            )));
        }
    };
    Ok(Dependency {
        name: name.to_owned(),
        source,
        allow,
    })
}

/// `.irq/deps/<name>-<rev>`, relative to the project root.
pub fn git_dir(name: &str, rev: &str) -> PathBuf {
    Path::new(DEPS_DIR).join(format!("{name}-{rev}"))
}

/// SHA-256 over a package's `irq.toml` and its listed sources, in path order.
pub fn package_hash(dir: &Path, manifest: &ProjectManifest) -> Result<String, ProjectError> {
    let mut files: Vec<PathBuf> = manifest.sources.clone();
    files.push(PathBuf::from(crate::MANIFEST_FILE));
    files.sort();
    let mut hasher = Sha256::new();
    for file in files {
        let bytes = fs::read(dir.join(&file)).map_err(|e| {
            error(
                "IRQ-PROJECT-IO",
                format!("cannot read `{}`: {e}", dir.join(&file).display()),
            )
        })?;
        let name: Vec<String> = file
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        let name = name.join("/");
        hasher.update((name.len() as u64).to_le_bytes());
        hasher.update(name.as_bytes());
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn lock_error(message: impl Into<String>) -> ProjectError {
    error("IRQ-PROJECT-LOCK", message)
}

/// Reads `irq.lock`; a missing file is an empty lock.
pub fn read_lock(root: &Path) -> Result<Vec<Locked>, ProjectError> {
    let path = root.join(LOCK_FILE);
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => {
            return Err(error(
                "IRQ-PROJECT-IO",
                format!("cannot read {LOCK_FILE}: {e}"),
            ));
        }
    };
    let mut entries: Vec<[Option<String>; 4]> = Vec::new();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[package]]" {
            entries.push(Default::default());
            continue;
        }
        let bad = || {
            lock_error(format!(
                "{LOCK_FILE} line {}: unexpected `{line}`; run `irq fetch`",
                n + 1
            ))
        };
        let (key, value) = line.split_once('=').ok_or_else(bad)?;
        let value = crate::parse_quoted(value.trim())
            .ok_or_else(bad)?
            .to_owned();
        let slot = match key.trim() {
            "name" => 0,
            "git" => 1,
            "rev" => 2,
            "sha256" => 3,
            _ => return Err(bad()),
        };
        let entry = entries.last_mut().ok_or_else(bad)?;
        if entry[slot].replace(value).is_some() {
            return Err(bad());
        }
    }
    entries
        .into_iter()
        .map(|[name, git, rev, sha256]| match (name, git, rev, sha256) {
            (Some(name), Some(git), Some(rev), Some(sha256)) => Ok(Locked {
                name,
                git,
                rev,
                sha256,
            }),
            _ => Err(lock_error(format!(
                "{LOCK_FILE}: an entry lacks name, git, rev or sha256; run `irq fetch`"
            ))),
        })
        .collect()
}

pub fn write_lock(root: &Path, locked: &[Locked]) -> Result<(), ProjectError> {
    let mut text = String::from(
        "# Written by `irq fetch`: the exact files of each git dependency.\n# Commit this file; do not edit it.\n",
    );
    for entry in locked {
        text.push_str(&format!(
            "\n[[package]]\nname = \"{}\"\ngit = \"{}\"\nrev = \"{}\"\nsha256 = \"{}\"\n",
            entry.name, entry.git, entry.rev, entry.sha256
        ));
    }
    fs::write(root.join(LOCK_FILE), text)
        .map_err(|e| error("IRQ-PROJECT-IO", format!("cannot write {LOCK_FILE}: {e}")))
}

/// Where a dependency's files are, relative to the project root. A git package
/// must be fetched and match `irq.lock`.
pub(crate) fn locate(
    root: &Path,
    dep: &Dependency,
    lock: &[Locked],
) -> Result<PathBuf, ProjectError> {
    match &dep.source {
        Source::Path(path) => {
            if !root.join(path).join(crate::MANIFEST_FILE).is_file() {
                return Err(error(
                    "IRQ-PROJECT-DEPENDENCY",
                    format!(
                        "dependency `{}`: `{}` has no {}",
                        dep.name,
                        path.display(),
                        crate::MANIFEST_FILE
                    ),
                ));
            }
            Ok(path.clone())
        }
        Source::Git { url, rev } => {
            let locked = lock
                .iter()
                .find(|l| l.name == dep.name && &l.git == url && &l.rev == rev)
                .ok_or_else(|| {
                    lock_error(format!(
                        "dependency `{}` at {rev} is not in {LOCK_FILE}: run `irq fetch`",
                        dep.name
                    ))
                })?;
            let dir = git_dir(&dep.name, rev);
            if !root.join(&dir).join(crate::MANIFEST_FILE).is_file() {
                return Err(error(
                    "IRQ-PROJECT-DEPENDENCY",
                    format!("dependency `{}` is not fetched: run `irq fetch`", dep.name),
                ));
            }
            let manifest = read_package_manifest(root, &dir, dep)?;
            let hash = package_hash(&root.join(&dir), &manifest)?;
            if hash != locked.sha256 {
                return Err(lock_error(format!(
                    "the files of `{}` in {} do not match {LOCK_FILE} (sha256 {hash}, locked {}): delete the folder and run `irq fetch`",
                    dep.name,
                    dir.display(),
                    locked.sha256
                )));
            }
            Ok(dir)
        }
    }
}

/// A dependency's own manifest: its name must be the dependency's, and it may
/// not have dependencies of its own.
pub(crate) fn read_package_manifest(
    root: &Path,
    dir: &Path,
    dep: &Dependency,
) -> Result<ProjectManifest, ProjectError> {
    let path = root.join(dir).join(crate::MANIFEST_FILE);
    let text = fs::read_to_string(&path).map_err(|e| {
        error(
            "IRQ-PROJECT-IO",
            format!("cannot read `{}`: {e}", path.display()),
        )
    })?;
    let manifest = crate::parse_manifest(&text).map_err(|e| ProjectError {
        message: format!("dependency `{}`: {}", dep.name, e.message),
        ..e
    })?;
    if manifest.name != dep.name {
        return Err(error(
            "IRQ-PROJECT-DEPENDENCY",
            format!(
                "dependency `{}` is a package named `{}`; use that name",
                dep.name, manifest.name
            ),
        ));
    }
    if !manifest.dependencies.is_empty() {
        return Err(error(
            "IRQ-PROJECT-DEPENDENCY",
            format!(
                "dependency `{}` has dependencies of its own, which are not supported yet",
                dep.name
            ),
        ));
    }
    Ok(manifest)
}

/// What `irq fetch` did for one git package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub locked: Locked,
    /// False when the package was already in `.irq/deps`.
    pub downloaded: bool,
}

fn git(args: &[&str], cwd: Option<&Path>) -> Result<String, ProjectError> {
    let mut command = Command::new("git");
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let output = command
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .map_err(|e| {
            error(
                "IRQ-PROJECT-FETCH",
                format!("cannot run git (it is needed to fetch dependencies): {e}"),
            )
        })?;
    if !output.status.success() {
        return Err(error(
            "IRQ-PROJECT-FETCH",
            format!(
                "git {} failed: {}",
                args.first().copied().unwrap_or_default(),
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Downloads one commit into `dest` (a new folder) and drops `.git`, so only
/// the files remain.
fn download(url: &str, rev: &str, dest: &Path) -> Result<(), ProjectError> {
    let tmp = dest.with_extension("partial");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).map_err(|e| {
        error(
            "IRQ-PROJECT-IO",
            format!("cannot create `{}`: {e}", tmp.display()),
        )
    })?;
    let result = (|| {
        git(&["init", "-q"], Some(&tmp))?;
        git(&["fetch", "-q", "--depth", "1", "--", url, rev], Some(&tmp))?;
        git(
            &[
                "-c",
                "advice.detachedHead=false",
                "checkout",
                "-q",
                "--detach",
                "FETCH_HEAD",
            ],
            Some(&tmp),
        )?;
        let head = git(&["rev-parse", "HEAD"], Some(&tmp))?;
        if head != rev {
            return Err(error(
                "IRQ-PROJECT-FETCH",
                format!("{url} gave commit {head}, not {rev}"),
            ));
        }
        fs::remove_dir_all(tmp.join(".git"))
            .map_err(|e| error("IRQ-PROJECT-IO", format!("cannot remove .git: {e}")))?;
        fs::rename(&tmp, dest).map_err(|e| {
            error(
                "IRQ-PROJECT-IO",
                format!("cannot move the package into place: {e}"),
            )
        })
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&tmp);
    }
    result
}

/// `irq fetch`: downloads every git dependency that is not in `.irq/deps` yet,
/// checks each against `irq.lock` (a package already locked must have the same
/// files), and rewrites the lock with exactly the manifest's git packages.
pub fn fetch(root: impl AsRef<Path>) -> Result<Vec<Fetched>, ProjectError> {
    let root = root.as_ref();
    let text = fs::read_to_string(root.join(crate::MANIFEST_FILE)).map_err(|e| {
        error(
            "IRQ-PROJECT-IO",
            format!("cannot read {}: {e}", crate::MANIFEST_FILE),
        )
    })?;
    let manifest = crate::parse_manifest(&text)?;
    let old = read_lock(root)?;
    let mut fetched = Vec::new();
    for dep in &manifest.dependencies {
        let Source::Git { url, rev } = &dep.source else {
            continue;
        };
        let dir = git_dir(&dep.name, rev);
        let full = root.join(&dir);
        let downloaded = !full.join(crate::MANIFEST_FILE).is_file();
        if downloaded {
            let _ = fs::remove_dir_all(&full);
            fs::create_dir_all(root.join(DEPS_DIR))
                .map_err(|e| error("IRQ-PROJECT-IO", format!("cannot create {DEPS_DIR}: {e}")))?;
            download(url, rev, &full)?;
        }
        let package = read_package_manifest(root, &dir, dep)?;
        let sha256 = package_hash(&full, &package)?;
        if let Some(before) = old
            .iter()
            .find(|l| l.name == dep.name && &l.git == url && &l.rev == rev)
            .filter(|l| l.sha256 != sha256)
        {
            return Err(lock_error(format!(
                "the files of `{}` at {rev} do not match {LOCK_FILE} (sha256 {sha256}, locked {}); delete `{}` and fetch again, and if it still differs, do not trust it",
                dep.name,
                before.sha256,
                dir.display()
            )));
        }
        fetched.push(Fetched {
            locked: Locked {
                name: dep.name.clone(),
                git: url.clone(),
                rev: rev.clone(),
                sha256,
            },
            downloaded,
        });
    }
    let locked: Vec<Locked> = fetched.iter().map(|f| f.locked.clone()).collect();
    if locked.is_empty() {
        if root.join(LOCK_FILE).exists() {
            fs::remove_file(root.join(LOCK_FILE))
                .map_err(|e| error("IRQ-PROJECT-IO", format!("cannot remove {LOCK_FILE}: {e}")))?;
        }
    } else {
        write_lock(root, &locked)?;
    }
    Ok(fetched)
}

/// A source of a package, relative to the project root (sources are checked
/// to be plain relative paths, so this cannot leave the package).
pub(crate) fn display_join(base: &Path, relative: &Path) -> PathBuf {
    base.join(relative)
}
