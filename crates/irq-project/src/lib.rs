//! Project loading for a deliberately small, dependency-free `irq.toml` profile.
//!
//! The accepted manifest is TOML-shaped but intentionally restricted to a
//! `[package]` table with `name` and `sources` keys and an optional
//! `[dependencies]` table (see [`deps`]). Unknown syntax is rejected, never
//! ignored. The parser is not a general-purpose TOML implementation.

#![forbid(unsafe_code)]

pub mod deps;

use std::{
    collections::HashSet,
    fmt, fs,
    path::{Component, Path, PathBuf},
};

use irq_ast::Module;

pub const MANIFEST_FILE: &str = "irq.toml";
pub const MAX_PROJECT_FILES: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectManifest {
    pub name: String,
    pub sources: Vec<PathBuf>,
    /// `[dependencies]`, in manifest order.
    pub dependencies: Vec<deps::Dependency>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedModule {
    /// Relative to the project root (a dependency's files are under
    /// `.irq/deps/...`, or under its `path`).
    pub relative_path: PathBuf,
    pub module: Module,
    /// The dependency this module comes from; `None` for the project's own.
    pub package: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub root: PathBuf,
    pub manifest: ProjectManifest,
    pub modules: Vec<LoadedModule>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectError {
    pub code: &'static str,
    pub message: String,
    pub relative_path: Option<PathBuf>,
    pub line: Option<usize>,
    /// Boxed to keep the error small (`PathBuf` is larger on Windows).
    pub span: Option<Box<irq_lexer::Span>>,
}

impl fmt::Display for ProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ProjectError {}

fn error(code: &'static str, message: impl Into<String>) -> ProjectError {
    ProjectError {
        code,
        message: message.into(),
        relative_path: None,
        line: None,
        span: None,
    }
}

/// Parse the intentionally restricted manifest grammar documented above.
pub fn parse_manifest(source: &str) -> Result<ProjectManifest, ProjectError> {
    #[derive(PartialEq)]
    enum Table {
        None,
        Package,
        Dependencies,
    }
    let mut table = Table::None;
    let mut saw_package = false;
    let mut saw_dependencies = false;
    let mut name = None;
    let mut sources = None;
    let mut dependencies: Vec<deps::Dependency> = Vec::new();
    for (line_no, raw) in source.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[package]" {
            if saw_package {
                return Err(error("IRQ-PROJECT-MANIFEST", "duplicate [package] table"));
            }
            saw_package = true;
            table = Table::Package;
            continue;
        }
        if line == "[dependencies]" {
            if saw_dependencies {
                return Err(error(
                    "IRQ-PROJECT-MANIFEST",
                    "duplicate [dependencies] table",
                ));
            }
            saw_dependencies = true;
            table = Table::Dependencies;
            continue;
        }
        if table == Table::None {
            return Err(error(
                "IRQ-PROJECT-MANIFEST",
                format!("unsupported manifest syntax on line {}", line_no + 1),
            ));
        }
        let Some((key, value)) = line.split_once('=') else {
            return Err(error(
                "IRQ-PROJECT-MANIFEST",
                format!("expected key = value on line {}", line_no + 1),
            ));
        };
        let key = key.trim();
        let value = value.trim();
        if table == Table::Dependencies {
            if dependencies.iter().any(|d| d.name == key) {
                return Err(error(
                    "IRQ-PROJECT-MANIFEST",
                    format!("duplicate dependency `{key}`"),
                ));
            }
            dependencies.push(deps::parse_dependency(key, value)?);
            continue;
        }
        match key {
            "name" => {
                if name.is_some() {
                    return Err(error("IRQ-PROJECT-MANIFEST", "duplicate package.name"));
                }
                let value = parse_quoted(value).ok_or_else(|| {
                    error(
                        "IRQ-PROJECT-MANIFEST",
                        "package.name must be a quoted string",
                    )
                })?;
                if !valid_identifier(value) {
                    return Err(error(
                        "IRQ-PROJECT-MANIFEST",
                        "package.name must be an ASCII identifier",
                    ));
                }
                name = Some(value.to_owned());
            }
            "sources" => {
                if sources.is_some() {
                    return Err(error("IRQ-PROJECT-MANIFEST", "duplicate package.sources"));
                }
                sources = Some(parse_string_array(value)?);
            }
            _ => {
                return Err(error(
                    "IRQ-PROJECT-MANIFEST",
                    format!("unknown package key `{key}`"),
                ));
            }
        }
    }
    if !saw_package {
        return Err(error("IRQ-PROJECT-MANIFEST", "missing [package] table"));
    }
    let name = name.ok_or_else(|| error("IRQ-PROJECT-MANIFEST", "missing package.name"))?;
    let sources =
        sources.ok_or_else(|| error("IRQ-PROJECT-MANIFEST", "missing package.sources"))?;
    if sources.is_empty() {
        return Err(error(
            "IRQ-PROJECT-MANIFEST",
            "package.sources must not be empty",
        ));
    }
    if sources.len() > MAX_PROJECT_FILES {
        return Err(error(
            "IRQ-PROJECT-LIMIT",
            format!("project exceeds the {MAX_PROJECT_FILES} source file limit"),
        ));
    }
    let mut unique = HashSet::new();
    for source in &sources {
        if source.is_absolute()
            || source
                .components()
                .any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(error(
                "IRQ-PROJECT-PATH",
                format!(
                    "source path `{}` must be relative and cannot contain `.` or `..`",
                    source.display()
                ),
            ));
        }
        if source.extension().is_none_or(|ext| ext != "irq") {
            return Err(error(
                "IRQ-PROJECT-PATH",
                format!(
                    "source path `{}` must have the .irq extension",
                    source.display()
                ),
            ));
        }
        if !unique.insert(source.clone()) {
            return Err(error(
                "IRQ-PROJECT-MANIFEST",
                format!("duplicate source path `{}`", source.display()),
            ));
        }
    }
    if dependencies.iter().any(|d| d.name == name) {
        return Err(error(
            "IRQ-PROJECT-MANIFEST",
            format!("package `{name}` cannot depend on itself"),
        ));
    }
    Ok(ProjectManifest {
        name,
        sources,
        dependencies,
    })
}

/// Load and parse every explicitly listed source in deterministic manifest order.
pub fn load_project(root: impl AsRef<Path>) -> Result<Project, ProjectError> {
    let requested_root = root.as_ref();
    let root = fs::canonicalize(requested_root).map_err(|e| {
        error(
            "IRQ-PROJECT-IO",
            format!(
                "cannot resolve project root `{}`: {e}",
                requested_root.display()
            ),
        )
    })?;
    if !root.is_dir() {
        return Err(error("IRQ-PROJECT-IO", "project root is not a directory"));
    }
    let manifest_path = root.join(MANIFEST_FILE);
    let text = fs::read_to_string(&manifest_path).map_err(|e| {
        error(
            "IRQ-PROJECT-IO",
            format!("cannot read `{}`: {e}", manifest_path.display()),
        )
    })?;
    let manifest = parse_manifest(&text)?;
    let mut modules = load_sources(&root, Path::new(""), &manifest, None)?;
    modules.extend(load_dependencies(&root, &manifest)?);
    let mut names = std::collections::HashMap::new();
    for loaded in &modules {
        if let Some(other) = names.insert(loaded.module.name.clone(), loaded.package.clone()) {
            let from = |p: &Option<String>| match p {
                Some(name) => format!("dependency `{name}`"),
                None => "this package".to_owned(),
            };
            let message = if other == loaded.package {
                format!("duplicate module name `{}`", loaded.module.name)
            } else {
                format!(
                    "module `{}` is defined by both {} and {}",
                    loaded.module.name,
                    from(&other),
                    from(&loaded.package)
                )
            };
            return Err(error("IRQ-PROJECT-DUPLICATE-MODULE", message));
        }
    }
    Ok(Project {
        root,
        manifest,
        modules,
    })
}

/// The modules of every dependency in `manifest`, each checked against
/// `irq.lock` and its `allow` list. `root` is the canonical project root.
pub fn load_dependencies(
    root: &Path,
    manifest: &ProjectManifest,
) -> Result<Vec<LoadedModule>, ProjectError> {
    let mut modules = Vec::new();
    if manifest.dependencies.is_empty() {
        return Ok(modules);
    }
    let lock = deps::read_lock(root)?;
    for dep in &manifest.dependencies {
        let dir = deps::locate(root, dep, &lock)?;
        let package = deps::read_package_manifest(root, &dir, dep)?;
        let loaded = load_sources(root, &dir, &package, Some(&dep.name))?;
        check_permissions(dep, &loaded)?;
        modules.extend(loaded);
    }
    Ok(modules)
}

/// Loads a package's listed sources: the project's own (`dir` empty) or a
/// dependency's (`dir` relative to the project root).
fn load_sources(
    root: &Path,
    dir: &Path,
    manifest: &ProjectManifest,
    package: Option<&str>,
) -> Result<Vec<LoadedModule>, ProjectError> {
    let package_root = fs::canonicalize(root.join(dir)).map_err(|e| {
        error(
            "IRQ-PROJECT-IO",
            format!("cannot resolve `{}`: {e}", dir.display()),
        )
    })?;
    let mut modules = Vec::with_capacity(manifest.sources.len());
    for relative_path in &manifest.sources {
        let shown = deps::display_join(dir, relative_path);
        let relative_path = &shown;
        let requested = root.join(relative_path);
        let canonical = fs::canonicalize(&requested).map_err(|e| {
            error(
                "IRQ-PROJECT-IO",
                format!("cannot resolve source `{}`: {e}", relative_path.display()),
            )
        })?;
        if !canonical.starts_with(&package_root) {
            return Err(error(
                "IRQ-PROJECT-PATH",
                format!(
                    "source `{}` resolves outside its package root",
                    relative_path.display()
                ),
            ));
        }
        if !canonical.is_file() {
            return Err(error(
                "IRQ-PROJECT-IO",
                format!("source `{}` is not a regular file", relative_path.display()),
            ));
        }
        let metadata = fs::metadata(&canonical).map_err(|e| {
            error(
                "IRQ-PROJECT-IO",
                format!("cannot inspect source `{}`: {e}", relative_path.display()),
            )
        })?;
        if metadata.len() > irq_lexer::MAX_SOURCE_BYTES as u64 {
            return Err(error(
                "IRQ-PROJECT-LIMIT",
                format!(
                    "source `{}` exceeds the {} byte limit",
                    relative_path.display(),
                    irq_lexer::MAX_SOURCE_BYTES
                ),
            ));
        }
        let source = fs::read_to_string(&canonical).map_err(|e| {
            error(
                "IRQ-PROJECT-IO",
                format!("cannot read source `{}`: {e}", relative_path.display()),
            )
        })?;
        let module = irq_parser::parse(&source).map_err(|e| ProjectError {
            code: e.code,
            message: e.message,
            relative_path: Some(relative_path.clone()),
            line: Some(e.line),
            span: e.span.map(Box::new),
        })?;
        modules.push(LoadedModule {
            relative_path: shown,
            module,
            package: package.map(str::to_owned),
        });
    }
    Ok(modules)
}

/// A dependency may take as parameters only the capabilities its `allow`
/// lists: capabilities reach code only as arguments, so this bounds what it
/// can do.
fn check_permissions(dep: &deps::Dependency, modules: &[LoadedModule]) -> Result<(), ProjectError> {
    for loaded in modules {
        for function in &loaded.module.functions {
            for parameter in &function.parameters {
                if !irq_ast::is_capability(&parameter.ty) {
                    continue;
                }
                let name = deps::capability_name(&parameter.ty);
                if !dep.allow.contains(&name) {
                    return Err(ProjectError {
                        code: "IRQ-PROJECT-PERMISSION",
                        message: format!(
                            "`{}.{}` takes `{}: {}`, but irq.toml does not allow `{name}` for dependency `{}`; add it to `allow` only if you trust the package with it",
                            loaded.module.name,
                            function.name,
                            parameter.name,
                            parameter.ty,
                            dep.name
                        ),
                        relative_path: Some(loaded.relative_path.clone()),
                        line: Some(function.line),
                        span: None,
                    });
                }
            }
        }
    }
    Ok(())
}

fn parse_quoted(value: &str) -> Option<&str> {
    value
        .strip_prefix('"')?
        .strip_suffix('"')
        .filter(|s| !s.contains('"') && !s.contains('\\'))
}

fn parse_string_array(value: &str) -> Result<Vec<PathBuf>, ProjectError> {
    let inner = value
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or_else(|| {
            error(
                "IRQ-PROJECT-MANIFEST",
                "package.sources must be a single-line array of quoted paths",
            )
        })?;
    let mut result = Vec::new();
    for part in inner.split(',') {
        let item = part.trim();
        if item.is_empty() {
            continue;
        }
        let path = parse_quoted(item).ok_or_else(|| {
            error(
                "IRQ-PROJECT-MANIFEST",
                "source entries must be quoted strings without escapes",
            )
        })?;
        if path.is_empty() {
            return Err(error("IRQ-PROJECT-PATH", "source path must not be empty"));
        }
        result.push(PathBuf::from(path));
    }
    Ok(result)
}

fn valid_identifier(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
        && chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir() -> PathBuf {
        // Tests run in parallel and macOS clocks tick in microseconds, so the time
        // alone can repeat: a per-process counter keeps every directory distinct.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("irq-project-test-{}-{id}-{n}", std::process::id()));
        fs::create_dir_all(path.join("src")).unwrap();
        path
    }
    fn source(module: &str) -> String {
        format!(
            "mod {module}\n\nfn run() -> i32\n  reads: none\n  writes: none\n  requires: true\n  ensures: true\n  body:\n    return 1\n"
        )
    }

    #[test]
    fn parses_manifest_and_rejects_unknown_or_unsafe_entries() {
        let parsed = parse_manifest(
            "[package]\nname = \"demo\"\nsources = [\"src/main.irq\", \"src/lib.irq\"]\n",
        )
        .unwrap();
        assert_eq!(parsed.name, "demo");
        assert_eq!(parsed.sources.len(), 2);
        for bad in [
            "../escape.irq",
            "/tmp/file.irq",
            "src\\\\escape.irq",
            "src/main.rs",
        ] {
            let manifest = format!("[package]\nname = \"demo\"\nsources = [\"{bad}\"]\n");
            assert!(parse_manifest(&manifest).is_err(), "accepted {bad}");
        }
        assert!(
            parse_manifest("[package]\nname = \"demo\"\nsources = []\nunknown = true\n").is_err()
        );
        assert!(
            parse_manifest(
                "[package]\nname = \"demo\"\nname = \"other\"\nsources = [\"src/a.irq\"]"
            )
            .is_err()
        );
        assert!(
            parse_manifest("[package]\nname = \"demo\"\nsources = [\"src/a.irq\", \"src/a.irq\"]")
                .is_err()
        );
        assert!(parse_manifest("[package]\nname = \"démo\"\nsources = [\"src/a.irq\"]").is_err());
    }

    #[test]
    fn loads_files_in_manifest_order_and_rejects_duplicate_module_names() {
        let root = temp_dir();
        fs::write(
            root.join("irq.toml"),
            "[package]\nname = \"demo\"\nsources = [\"src/a.irq\", \"src/b.irq\"]\n",
        )
        .unwrap();
        fs::write(root.join("src/a.irq"), source("alpha")).unwrap();
        fs::write(root.join("src/b.irq"), source("beta")).unwrap();
        let project = load_project(&root).unwrap();
        assert_eq!(
            project
                .modules
                .iter()
                .map(|m| m.module.name.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "beta"]
        );
        fs::write(root.join("src/b.irq"), source("alpha")).unwrap();
        assert_eq!(
            load_project(&root).unwrap_err().code,
            "IRQ-PROJECT-DUPLICATE-MODULE"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_that_escape_project_root() {
        use std::os::unix::fs::symlink;
        let root = temp_dir();
        let outside = root.with_extension("outside.irq");
        fs::write(&outside, source("escape")).unwrap();
        symlink(&outside, root.join("src/link.irq")).unwrap();
        fs::write(
            root.join("irq.toml"),
            "[package]\nname = \"demo\"\nsources = [\"src/link.irq\"]\n",
        )
        .unwrap();
        assert_eq!(load_project(&root).unwrap_err().code, "IRQ-PROJECT-PATH");
        fs::remove_file(root.join("src/link.irq")).unwrap();
        fs::remove_dir_all(root).unwrap();
        fs::remove_file(outside).unwrap();
    }

    const REV: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn parses_dependencies_and_rejects_loose_ones() {
        let m = parse_manifest(&format!(
            "[package]\nname = \"app\"\nsources = [\"src/a.irq\"]\n\n[dependencies]\nlib = {{ git = \"https://example.com/lib.git\", rev = \"{REV}\", allow = [\"http\", \"current_user\"] }}\nnear = {{ path = \"../near\", allow = [] }}\n"
        ))
        .unwrap();
        assert_eq!(m.dependencies.len(), 2);
        assert_eq!(
            m.dependencies[0].source,
            deps::Source::Git {
                url: "https://example.com/lib.git".into(),
                rev: REV.into()
            }
        );
        assert_eq!(m.dependencies[0].allow, ["http", "current_user"]);
        assert_eq!(
            m.dependencies[1].source,
            deps::Source::Path("../near".into())
        );
        let head = "[package]\nname = \"app\"\nsources = [\"src/a.irq\"]\n[dependencies]\n";
        for (bad, why) in [
            (
                "lib = { git = \"https://x/l.git\", rev = \"main\", allow = [] }".to_string(),
                "full commit",
            ),
            (
                format!("lib = {{ git = \"http://x/l.git\", rev = \"{REV}\", allow = [] }}"),
                "https://",
            ),
            (
                format!("lib = {{ git = \"https://x/l.git\", rev = \"{REV}\" }}"),
                "needs `allow`",
            ),
            (
                format!(
                    "lib = {{ git = \"https://x/l.git\", rev = \"{REV}\", allow = [\"root\"] }}"
                ),
                "not a capability",
            ),
            (
                format!(
                    "lib = {{ git = \"https://x/l.git\", path = \"../l\", rev = \"{REV}\", allow = [] }}"
                ),
                "either",
            ),
            (
                "lib = { git = \"https://x/l.git\", allow = [] }".into(),
                "needs `rev`",
            ),
            ("lib = { path = \"/abs\", allow = [] }".into(), "relative"),
            (
                "lib = { path = \"../l\", allow = [], extra = \"1\" }".into(),
                "unknown key",
            ),
            ("lib = \"1.0\"".into(), "inline table"),
            (
                "lib = { path = \"../l\", allow = [] }\nlib = { path = \"../m\", allow = [] }"
                    .into(),
                "duplicate",
            ),
            ("app = { path = \"../l\", allow = [] }".into(), "itself"),
        ] {
            let err = parse_manifest(&format!("{head}{bad}\n")).unwrap_err();
            assert!(err.message.contains(why), "{bad}: {}", err.message);
        }
    }

    fn package(dir: &Path, name: &str, body: &str, extra: &str) {
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(
            dir.join("irq.toml"),
            format!("[package]\nname = \"{name}\"\nsources = [\"src/{name}.irq\"]\n{extra}"),
        )
        .unwrap();
        fs::write(
            dir.join(format!("src/{name}.irq")),
            format!("mod {name}\n\n{body}"),
        )
        .unwrap();
    }

    const PURE: &str = "pub fn shout(text: str) -> str\n  body:\n    return text + \"!\"\n";
    const CLOCKED: &str =
        "pub fn stamp(clock: Clock) -> i64\n  reads: clock\n  body:\n    return now_ms(clock)\n";

    fn app(root: &Path, deps: &str) {
        package(
            root,
            "app",
            "pub fn run() -> i32\n  body:\n    return 1\n",
            &format!("\n[dependencies]\n{deps}\n"),
        );
    }

    #[test]
    fn path_dependencies_load_within_their_permissions() {
        let base = temp_dir();
        let root = base.join("app");
        package(&base.join("lib"), "lib", &format!("{PURE}\n{CLOCKED}"), "");
        app(&root, "lib = { path = \"../lib\", allow = [] }");
        let err = load_project(&root).unwrap_err();
        assert_eq!(err.code, "IRQ-PROJECT-PERMISSION");
        assert!(
            err.message.contains("`lib.stamp` takes `clock: Clock`"),
            "{}",
            err.message
        );
        assert_eq!(
            err.relative_path.as_deref(),
            Some(Path::new("../lib/src/lib.irq"))
        );
        app(&root, "lib = { path = \"../lib\", allow = [\"clock\"] }");
        let project = load_project(&root).unwrap();
        let names: Vec<_> = project
            .modules
            .iter()
            .map(|m| (m.module.name.as_str(), m.package.as_deref()))
            .collect();
        assert_eq!(names, [("app", None), ("lib", Some("lib"))]);
        // The package must be the one named, have no dependencies of its own,
        // and not reuse a module name.
        app(&root, "other = { path = \"../lib\", allow = [\"clock\"] }");
        assert!(
            load_project(&root)
                .unwrap_err()
                .message
                .contains("named `lib`")
        );
        package(
            &base.join("lib"),
            "lib",
            PURE,
            "[dependencies]\nx = { path = \"../x\", allow = [] }\n",
        );
        app(&root, "lib = { path = \"../lib\", allow = [] }");
        assert!(
            load_project(&root)
                .unwrap_err()
                .message
                .contains("not supported yet")
        );
        package(&base.join("lib"), "app", PURE, "");
        app(&root, "app2 = { path = \"../lib\", allow = [] }");
        assert!(load_project(&root).is_err());
        fs::remove_dir_all(base).unwrap();
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    #[test]
    fn git_dependencies_are_fetched_locked_and_checked() {
        if std::process::Command::new("git")
            .arg("--version")
            .output()
            .is_err()
        {
            return;
        }
        let base = temp_dir();
        let repo = base.join("lib");
        package(&repo, "lib", PURE, "");
        git(&repo, &["init", "-q"]);
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-qm", "v1"]);
        let rev = git(&repo, &["rev-parse", "HEAD"]);
        let path = repo.display().to_string().replace('\\', "/");
        let url = if path.starts_with('/') {
            format!("file://{path}")
        } else {
            format!("file:///{path}")
        };
        let root = base.join("app");
        app(
            &root,
            &format!("lib = {{ git = \"{url}\", rev = \"{rev}\", allow = [] }}"),
        );
        // Nothing is downloaded while loading.
        assert_eq!(load_project(&root).unwrap_err().code, "IRQ-PROJECT-LOCK");
        let fetched = deps::fetch(&root).unwrap();
        assert!(fetched[0].downloaded);
        assert_eq!(deps::read_lock(&root).unwrap(), [fetched[0].locked.clone()]);
        assert!(!root.join(deps::git_dir("lib", &rev)).join(".git").exists());
        assert_eq!(load_project(&root).unwrap().modules.len(), 2);
        assert!(!deps::fetch(&root).unwrap()[0].downloaded);
        // Changed files are refused until fetched again.
        let source = root.join(deps::git_dir("lib", &rev)).join("src/lib.irq");
        fs::write(&source, format!("mod lib\n\n{CLOCKED}")).unwrap();
        assert_eq!(load_project(&root).unwrap_err().code, "IRQ-PROJECT-LOCK");
        assert_eq!(deps::fetch(&root).unwrap_err().code, "IRQ-PROJECT-LOCK");
        fs::remove_dir_all(root.join(deps::DEPS_DIR)).unwrap();
        deps::fetch(&root).unwrap();
        load_project(&root).unwrap();
        // A commit that does not exist is not fetched.
        app(
            &root,
            &format!("lib = {{ git = \"{url}\", rev = \"{REV}\", allow = [] }}"),
        );
        assert_eq!(deps::fetch(&root).unwrap_err().code, "IRQ-PROJECT-FETCH");
        assert!(!root.join(deps::git_dir("lib", REV)).exists());
        // Without git dependencies there is no lock.
        app(&root, "");
        deps::fetch(&root).unwrap();
        assert!(!root.join(deps::LOCK_FILE).exists());
        fs::remove_dir_all(base).unwrap();
    }
}
