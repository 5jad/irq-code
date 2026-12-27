#![forbid(unsafe_code)]
use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

mod habits;
mod lsp;
mod mcp;

use irq_diagnostics::{ByteSpan, Diagnostic, Label, SourceMap, codes, render_json};

fn main() -> ExitCode {
    let mut args: Vec<String> = env::args().collect();
    // `irq mcp` runs each tool call as `irq __sandbox <memory> <cpu> <command...>`.
    if args.get(1).is_some_and(|c| c == "__sandbox") {
        match mcp::enter_sandbox(&args) {
            Some(rest) => args = rest,
            None => return ExitCode::from(2),
        }
    }
    match args.get(1).map(String::as_str) {
        Some("mcp") if args.len() == 2 => {
            let stdin = std::io::stdin();
            return ExitCode::from(mcp::serve(&mut stdin.lock(), &mut std::io::stdout()) as u8);
        }
        Some("__mcp-manifest") if args.len() == 3 => return mcp::manifest(Path::new(&args[2])),
        Some("__mcp-run") if args.len() >= 5 => {
            return mcp::run_child(Path::new(&args[2]), &args[3], &args[4], &args[5..]);
        }
        _ => {}
    }
    // `irq build --bin <file.irq> <output>` builds a command-line program.
    let program =
        args.get(1).is_some_and(|c| c == "build") && args.get(2).is_some_and(|a| a == "--bin");
    if program {
        args.remove(2);
    }
    // `irq fix --write <file.irq>` writes the fixed source back to the file.
    let write_fixes =
        args.get(1).is_some_and(|c| c == "fix") && args.get(2).is_some_and(|a| a == "--write");
    if write_fixes {
        args.remove(2);
    }
    let command = args.get(1).map(String::as_str).unwrap_or("");
    if command == "lsp" && args.len() == 2 {
        let stdin = std::io::stdin();
        let code = lsp::serve(&mut stdin.lock(), &mut std::io::stdout());
        return ExitCode::from(code as u8);
    }
    if command == "web" {
        return web_command(&args);
    }
    if matches!(command, "--version" | "version") && args.len() == 2 {
        println!("irq {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if matches!(command, "--help" | "-h" | "help") && args.len() == 2 {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    if command == "prompt" && args.len() == 2 {
        print!("{LLM_GUIDE}");
        return ExitCode::SUCCESS;
    }
    let valid_args = match command {
        "check" | "check-project" | "emit-rust" | "fmt" | "fix" | "emit-rust-project"
        | "verify" | "test" | "fetch" | "test-project" => args.len() == 3,
        "run-project" => args.len() >= 5,
        "build" => args.len() == 4,
        "run" | "interpret" => args.len() >= 4,
        _ => false,
    };
    if !valid_args {
        emit_error(
            &[Diagnostic::error(
                codes::INVALID_USAGE,
                "usage_error",
                "usage: irq <check|check-project|emit-rust|fmt|fix [--write]|verify|test> <file.irq|project-dir> | irq build [--bin] <file.irq> <output> | irq run <file.irq> <function> [args...] | irq interpret <file.irq> <function> [args...] | irq emit-rust-project <dir> | irq fetch <dir> | irq run-project <dir> <module> <function> [args...] | irq web <check|routes|build|serve> <app> ... | irq prompt | irq lsp | irq --version | irq --help",
            )],
            &SourceMap::default(),
        );
        return ExitCode::from(2);
    }

    if command == "fetch" {
        return fetch(&args[2]);
    }
    if command == "check-project" {
        return match analyze_project(&args[2]) {
            Ok((project, _)) => {
                let imports: usize = project.modules.iter().map(|m| m.module.uses.len()).sum();
                println!(
                    "{{\"status\":\"ok\",\"kind\":\"project_check\",\"phase\":\"project\",\"package\":{:?},\"modules\":{},\"imports\":{imports},\"checks\":[\"imports\",\"import_cycles\",\"privacy\",\"cross_module_types\",\"effects\"],\"not_checked\":[\"contract_proofs (run irq verify)\",\"termination\"]}}",
                    project.manifest.name,
                    project.modules.len()
                );
                ExitCode::SUCCESS
            }
            Err(code) => code,
        };
    }
    if command == "test-project" {
        return test_project(&args[2]);
    }
    if command == "emit-rust-project" || command == "run-project" {
        let (_, modules) = match analyze_project(&args[2]) {
            Ok(result) => result,
            Err(code) => return code,
        };
        let generated = if command == "emit-rust-project" {
            irq_codegen_rust::emit_project(&modules)
        } else {
            irq_codegen_rust::emit_project_runner(&modules, &args[3], &args[4])
        };
        return match generated {
            Ok(code) if command == "emit-rust-project" => {
                print!("{code}");
                ExitCode::SUCCESS
            }
            Ok(code) => compile_and_run(code, &args[5..], &SourceMap::default()),
            Err(error) => {
                emit_error(
                    &[Diagnostic::error(
                        codes::CODEGEN_ERROR,
                        "codegen_error",
                        error.to_string(),
                    )],
                    &SourceMap::default(),
                );
                ExitCode::FAILURE
            }
        };
    }

    let input_path = PathBuf::from(&args[2]);
    if let Ok(metadata) = fs::metadata(&input_path)
        && metadata.len() > irq_lexer::MAX_SOURCE_BYTES as u64
    {
        emit_error(
            &[Diagnostic::error(
                codes::SOURCE_TOO_LARGE,
                "resource_limit",
                format!(
                    "source exceeds the {} byte limit",
                    irq_lexer::MAX_SOURCE_BYTES
                ),
            )],
            &SourceMap::default(),
        );
        return ExitCode::FAILURE;
    }
    let source = match read_source(&input_path) {
        Ok(source) => source,
        Err(error) => {
            let oversized = error.to_string().starts_with("source exceeds the ");
            emit_error(
                &[Diagnostic::error(
                    if oversized {
                        codes::SOURCE_TOO_LARGE
                    } else {
                        codes::IO_ERROR
                    },
                    if oversized {
                        "resource_limit"
                    } else {
                        "io_error"
                    },
                    format!("cannot read `{}`: {error}", input_path.display()),
                )],
                &SourceMap::default(),
            );
            return ExitCode::FAILURE;
        }
    };
    let mut sources = SourceMap::default();
    let file_id = sources.add_file(input_path.to_string_lossy().into_owned(), source.clone());
    if command == "fix" {
        return apply_fixes(&source, write_fixes.then_some(input_path.as_path()));
    }

    let module = match irq_parser::parse_all(&source) {
        Ok(module) => module,
        Err(errors) => {
            let diagnostics: Vec<_> = errors
                .into_iter()
                .map(|error| {
                    let fix = habits::any(&source, error.line, &error.message);
                    let diagnostic = with_check_fix(
                        Diagnostic::error(error.code, "parse_error", error.message),
                        fix,
                    );
                    match error.span {
                        Some(span) => diagnostic.with_label(Label::primary(
                            file_id,
                            ByteSpan {
                                start: span.start,
                                end: span.end,
                            },
                            "here",
                        )),
                        None => add_line_label(diagnostic, &sources, file_id, error.line),
                    }
                })
                .collect();
            emit_error(&diagnostics, &sources);
            return ExitCode::FAILURE;
        }
    };
    if command == "fmt" {
        return match irq_parser::format_source(&source) {
            Ok(formatted) => {
                print!("{formatted}");
                ExitCode::SUCCESS
            }
            Err(_) => ExitCode::FAILURE,
        };
    }
    if let Err(errors) = irq_check::check(&module) {
        let diagnostics: Vec<_> = errors
            .into_iter()
            .map(|error| {
                let fix = check_fix(&source, &module, &error);
                let diagnostic = with_check_fix(
                    Diagnostic::error(error.code, "type_error", error.message),
                    fix,
                );
                let function_line = module
                    .functions
                    .iter()
                    .find(|f| f.name == error.function)
                    .map(|f| f.line);
                match (error.span, error.line.or(function_line)) {
                    (Some((start, end)), _) => diagnostic.with_label(Label::primary(
                        file_id,
                        ByteSpan { start, end },
                        "here",
                    )),
                    (None, Some(line)) => add_line_label(diagnostic, &sources, file_id, line),
                    (None, None) => diagnostic,
                }
            })
            .collect();
        emit_error(&diagnostics, &sources);
        return ExitCode::FAILURE;
    }
    if command == "test" {
        return match irq_hir::lower_with_tests(&module, &[]) {
            Ok((hir, tests)) => {
                let results: Vec<TestResult> = tests
                    .iter()
                    .zip(&module.tests)
                    .map(|((name, function), test)| {
                        if test.fresh_db {
                            return TestResult {
                                name: name.clone(),
                                kind: "irq",
                                file: None,
                                line: test.line,
                                failure: Some(
                                    "`db: fresh` needs an irq-web app's database: run `irq web test`"
                                        .to_owned(),
                                ),
                            };
                        }
                        run_irq_test(
                            std::slice::from_ref(&hir),
                            0,
                            name,
                            function,
                            test.line,
                            None,
                            None,
                        )
                    })
                    .collect();
                test_report(&results)
            }
            Err(error) => {
                emit_error(
                    &[Diagnostic::error(
                        codes::TYPE_EXPRESSION,
                        "hir_lowering_error",
                        error.to_string(),
                    )],
                    &sources,
                );
                ExitCode::FAILURE
            }
        };
    }
    let hir = match irq_hir::lower(&module) {
        Ok(hir) => hir,
        Err(error) => {
            emit_error(
                &[Diagnostic::error(
                    codes::TYPE_EXPRESSION,
                    "hir_lowering_error",
                    error.to_string(),
                )],
                &sources,
            );
            return ExitCode::FAILURE;
        }
    };

    if matches!(command, "emit-rust" | "build" | "run")
        && irq_codegen_rust::needs_database(std::slice::from_ref(&hir))
    {
        emit_error(
            &[Diagnostic::error(
                codes::INVALID_USAGE,
                "usage_error",
                "a module that takes `Db` runs inside an irq-web app: `irq web dev`, `irq web test` or `irq web build`",
            )],
            &sources,
        );
        return ExitCode::FAILURE;
    }
    if matches!(command, "emit-rust" | "build" | "run")
        && irq_codegen_rust::needs_uploads(std::slice::from_ref(&hir))
    {
        emit_error(
            &[Diagnostic::error(
                codes::INVALID_USAGE,
                "usage_error",
                "a module that takes files (`Upload`, `Uploads`, `Download`) runs inside an irq-web app: `irq web dev`, `irq web test` or `irq web build`",
            )],
            &sources,
        );
        return ExitCode::FAILURE;
    }
    match command {
        "emit-rust" => match irq_codegen_rust::emit(&hir) {
            Ok(code) => {
                print!("{code}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                emit_error(
                    &[Diagnostic::error(
                        codes::CODEGEN_ERROR,
                        "codegen_error",
                        error.to_string(),
                    )],
                    &sources,
                );
                ExitCode::FAILURE
            }
        },
        "build" => build_rust(&hir, &args[3], program, &sources),
        "verify" => verify_contracts(&hir),
        "interpret" => interpret(&hir, &args[3], &args[4..]),
        "run" => run_function(&hir, &args[3], &args[4..], &sources),
        _ => {
            println!(
                "{{\"status\":\"ok\",\"phase\":\"module\",\"checks\":[\"syntax\",\"types\",\"immutability\",\"return_paths\",\"control_flow\",\"constant_zero_division\",\"constant_integer_range\",\"explicit_results\",\"exhaustive_match\",\"error_propagation\",\"contract_typing\",\"effects\",\"capabilities\",\"bounds_proofs\",\"typed_hir_lowering\"],\"not_checked\":[\"contract_proofs (run irq verify)\",\"termination\",\"multi_module_resolution (run irq check-project)\"],\"backend\":\"rust\",\"generated_runtime_guards\":[\"integer_overflow\",\"division_by_zero\",\"out_of_bounds\",\"requires\",\"ensures\"],\"module\":{:?},\"functions\":{}}}",
                module.name,
                module.functions.len()
            );
            ExitCode::SUCCESS
        }
    }
}

/// `irq fetch <dir>`: downloads the git dependencies that are not in
/// `.irq/deps` yet, checks them against `irq.lock` and rewrites it, then
/// loads the project so a package that asks for more than `allow` fails here.
fn fetch(root: &str) -> ExitCode {
    let failed = |error: irq_project::ProjectError| {
        emit_error(
            &[Diagnostic::error(
                error.code,
                "project_error",
                error.message,
            )],
            &SourceMap::default(),
        );
        ExitCode::FAILURE
    };
    let fetched = match irq_project::deps::fetch(root) {
        Ok(fetched) => fetched,
        Err(error) => return failed(error),
    };
    if let Err(error) = irq_project::load_project(root) {
        return failed(error);
    }
    let packages: Vec<String> = fetched
        .iter()
        .map(|f| {
            format!(
                "{{\"name\":{:?},\"git\":{:?},\"rev\":{:?},\"sha256\":{:?},\"downloaded\":{}}}",
                f.locked.name, f.locked.git, f.locked.rev, f.locked.sha256, f.downloaded
            )
        })
        .collect();
    println!(
        "{{\"status\":\"ok\",\"kind\":\"fetch\",\"lock\":{:?},\"packages\":[{}]}}",
        irq_project::deps::LOCK_FILE,
        packages.join(",")
    );
    ExitCode::SUCCESS
}

/// Loads, checks and lowers every module of a project, resolving `use` between
/// modules. On failure the diagnostics are printed and the exit code returned.
/// Runs the test blocks of every module of a project, in the interpreter, with
/// the other modules importable.
fn test_project(root: &str) -> ExitCode {
    let (project, _) = match analyze_project(root) {
        Ok(result) => result,
        Err(code) => return code,
    };
    let interfaces: Vec<irq_ast::Interface> = project
        .modules
        .iter()
        .map(|m| irq_ast::interface(&m.module))
        .collect();
    let mut modules = Vec::new();
    let mut tests = Vec::new();
    for (index, loaded) in project.modules.iter().enumerate() {
        let others: Vec<irq_ast::Interface> = interfaces
            .iter()
            .filter(|i| i.module != loaded.module.name)
            .cloned()
            .collect();
        match irq_hir::lower_with_tests(&loaded.module, &others) {
            Ok((hir, names)) => {
                for ((name, function), test) in names.into_iter().zip(&loaded.module.tests) {
                    tests.push((
                        index,
                        name,
                        function,
                        test.line,
                        loaded.relative_path.clone(),
                    ));
                }
                modules.push(hir);
            }
            Err(error) => {
                emit_error(
                    &[Diagnostic::error(
                        codes::TYPE_EXPRESSION,
                        "hir_lowering_error",
                        format!("module `{}`: {error}", loaded.module.name),
                    )],
                    &SourceMap::default(),
                );
                return ExitCode::FAILURE;
            }
        }
    }
    let results: Vec<TestResult> = tests
        .iter()
        .map(|(index, name, function, line, file)| {
            run_irq_test(
                &modules,
                *index,
                name,
                function,
                *line,
                Some(file.to_string_lossy().into_owned()),
                None,
            )
        })
        .collect();
    test_report(&results)
}

fn analyze_project(root: &str) -> Result<(irq_project::Project, Vec<irq_hir::Module>), ExitCode> {
    let project = match irq_project::load_project(root) {
        Ok(project) => project,
        Err(error) => {
            let mut sources = SourceMap::default();
            let kind = if error.code.starts_with("IRQ-PROJECT") {
                "project_error"
            } else {
                "parse_error"
            };
            let diagnostic = Diagnostic::error(error.code, kind, error.message);
            let diagnostic = if let Some(relative) = error.relative_path {
                let full_path = Path::new(root).join(&relative);
                match read_source(&full_path) {
                    Ok(source) => {
                        let file_id =
                            sources.add_file(relative.to_string_lossy().into_owned(), source);
                        if let Some(span) = error.span {
                            diagnostic.with_label(Label::primary(
                                file_id,
                                ByteSpan {
                                    start: span.start,
                                    end: span.end,
                                },
                                "here",
                            ))
                        } else {
                            add_line_label(diagnostic, &sources, file_id, error.line.unwrap_or(1))
                        }
                    }
                    Err(_) => diagnostic,
                }
            } else {
                diagnostic
            };
            emit_error(&[diagnostic], &sources);
            return Err(ExitCode::FAILURE);
        }
    };
    let interfaces: Vec<irq_ast::Interface> = project
        .modules
        .iter()
        .map(|m| irq_ast::interface(&m.module))
        .collect();
    let mut hir_modules = Vec::new();

    let mut sources = SourceMap::default();
    let mut diagnostics = Vec::new();
    for loaded in &project.modules {
        let path = project.root.join(&loaded.relative_path);
        let source = match read_source(&path) {
            Ok(source) => source,
            Err(error) => {
                diagnostics.push(Diagnostic::error(
                    codes::IO_ERROR,
                    "io_error",
                    format!("cannot read `{}`: {error}", loaded.relative_path.display()),
                ));
                continue;
            }
        };
        let text = source.clone();
        let file_id = sources.add_file(loaded.relative_path.to_string_lossy().into_owned(), source);
        let others: Vec<irq_ast::Interface> = interfaces
            .iter()
            .filter(|i| i.module != loaded.module.name)
            .cloned()
            .collect();
        if let Some(cycle) = import_cycle(&project, &loaded.module.name) {
            let line = loaded.module.uses.first().map_or(1, |u| u.line);
            diagnostics.push(add_line_label(
                Diagnostic::error(
                    codes::TYPE_UNKNOWN_NAME,
                    "import_cycle",
                    format!("import cycle: {}", cycle.join(" -> ")),
                ),
                &sources,
                file_id,
                line,
            ));
            continue;
        }
        match irq_check::check_with(&loaded.module, &others) {
            Ok(()) => match irq_hir::lower_with(&loaded.module, &others) {
                Ok(hir) => hir_modules.push(hir),
                Err(error) => diagnostics.push(Diagnostic::error(
                    codes::TYPE_EXPRESSION,
                    "hir_lowering_error",
                    format!("module `{}`: {error}", loaded.module.name),
                )),
            },
            Err(errors) => {
                diagnostics.extend(errors.into_iter().map(|error| {
                    let diagnostic = with_check_fix(
                        Diagnostic::error(error.code, "type_error", error.message.clone()),
                        check_fix(&text, &loaded.module, &error),
                    );
                    let function_line = loaded
                        .module
                        .functions
                        .iter()
                        .find(|f| f.name == error.function)
                        .map(|f| f.line);
                    match (error.span, error.line.or(function_line)) {
                        (Some((start, end)), _) => diagnostic.with_label(Label::primary(
                            file_id,
                            ByteSpan { start, end },
                            "here",
                        )),
                        (None, Some(line)) => add_line_label(diagnostic, &sources, file_id, line),
                        (None, None) => diagnostic,
                    }
                }));
            }
        }
    }
    if !diagnostics.is_empty() {
        emit_error(&diagnostics, &sources);
        return Err(ExitCode::FAILURE);
    }
    Ok((project, hir_modules))
}

/// The first import cycle through `start` (module names, ending where it began).
fn import_cycle(project: &irq_project::Project, start: &str) -> Option<Vec<String>> {
    let uses = |name: &str| -> Vec<String> {
        let mut names: Vec<String> = project
            .modules
            .iter()
            .find(|m| m.module.name == name)
            .map(|m| m.module.uses.iter().map(|u| u.module.clone()).collect())
            .unwrap_or_default();
        names.sort();
        names
    };
    fn search(
        current: &str,
        start: &str,
        path: &mut Vec<String>,
        uses: &dyn Fn(&str) -> Vec<String>,
    ) -> bool {
        for next in uses(current) {
            // `use self` is reported by the checker with its own message.
            if next == start && current == start && path.len() == 1 {
                continue;
            }
            if next == start {
                path.push(next);
                return true;
            }
            if path.contains(&next) {
                continue;
            }
            path.push(next.clone());
            if search(&next, start, path, uses) {
                return true;
            }
            path.pop();
        }
        false
    }
    let mut path = vec![start.to_owned()];
    search(start, start, &mut path, &uses).then_some(path)
}

fn with_check_fix(diagnostic: Diagnostic, fix: Option<irq_check::CheckFix>) -> Diagnostic {
    match fix {
        Some(fix) => diagnostic.with_fix(irq_diagnostics::Fix {
            line: fix.line,
            find: fix.find,
            replace: fix.replace,
        }),
        None => diagnostic,
    }
}

/// Applies a fix when `find` occurs exactly once on its line. Returns the new source.
/// The fix for a check error: the checker's own, or else a habit of another
/// language on its line (or its function's line, for a signature).
fn check_fix(
    source: &str,
    module: &irq_ast::Module,
    error: &irq_check::CheckError,
) -> Option<irq_check::CheckFix> {
    error.fix.clone().or_else(|| {
        let function_line = module
            .functions
            .iter()
            .find(|f| f.name == error.function)
            .map(|f| f.line);
        habits::any(source, error.line.or(function_line)?, &error.message)
    })
}

fn apply_fix(source: &str, fix: &irq_check::CheckFix) -> Option<String> {
    let mut lines: Vec<&str> = source.split_inclusive('\n').collect();
    let line = *lines.get(fix.line.checked_sub(1)?)?;
    if line.matches(fix.find.as_str()).count() != 1 {
        return None;
    }
    let edited = line.replacen(fix.find.as_str(), &fix.replace, 1);
    lines[fix.line - 1] = &edited;
    Some(lines.concat())
}

/// `irq fix`: repeatedly applies the checker's mechanical fixes (one per round, then
/// re-checks), prints the resulting source, and reports on stderr what is left.
/// Applies machine fixes until none is left. Prints the result, or with `write`
/// saves it to that file (only when a fix changed it).
fn apply_fixes(source: &str, write: Option<&Path>) -> ExitCode {
    let mut current = source.to_owned();
    let mut applied = 0;
    let mut remaining = 0;
    for _ in 0..32 {
        // Each error with its fix: the checker's, or a habit of another language.
        let fixes: Vec<Option<irq_check::CheckFix>> = match irq_parser::parse_all(&current) {
            Ok(module) => irq_check::check(&module)
                .err()
                .unwrap_or_default()
                .into_iter()
                .map(|error| check_fix(&current, &module, &error))
                .collect(),
            Err(errors) => errors
                .iter()
                .map(|error| habits::any(&current, error.line, &error.message))
                .collect(),
        };
        remaining = fixes.len();
        let next = fixes
            .iter()
            .flatten()
            .find_map(|fix| apply_fix(&current, fix));
        match next {
            Some(fixed) => {
                current = fixed;
                applied += 1;
            }
            None => break,
        }
    }
    let written = match write {
        Some(path) if current != source => {
            if let Err(error) = fs::write(path, &current) {
                emit_error(
                    &[Diagnostic::error(
                        codes::IO_ERROR,
                        "io_error",
                        format!("cannot write `{}`: {error}", path.display()),
                    )],
                    &SourceMap::default(),
                );
                return ExitCode::FAILURE;
            }
            ",\"written\":true"
        }
        Some(_) => ",\"written\":false",
        None => {
            print!("{current}");
            ""
        }
    };
    eprintln!(
        "{{\"status\":\"fix\",\"applied\":{applied},\"remaining_errors\":{remaining}{written}}}"
    );
    if remaining == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn read_source(path: &Path) -> std::io::Result<String> {
    let file = fs::File::open(path)?;
    let mut bytes = Vec::new();
    file.take((irq_lexer::MAX_SOURCE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > irq_lexer::MAX_SOURCE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "source exceeds the {} byte limit",
                irq_lexer::MAX_SOURCE_BYTES
            ),
        ));
    }
    String::from_utf8(bytes)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
}

fn add_line_label(
    diagnostic: Diagnostic,
    sources: &SourceMap,
    file_id: irq_diagnostics::FileId,
    line: usize,
) -> Diagnostic {
    match sources.line_span(file_id, line) {
        Some(span) => diagnostic.with_label(Label::primary(file_id, span, "here")),
        None => diagnostic,
    }
}

fn emit_error(diagnostics: &[Diagnostic], sources: &SourceMap) {
    println!("{}", render_json(diagnostics, sources));
}

const HELP: &str = "\
irq: a programming language for AI-written code

Usage: irq <command> [arguments]

Single files:
  check <file.irq>              type-check; print JSON diagnostics
  fmt <file.irq>                print the formatted source
  fix [--write] <file.irq>      apply machine fixes; print the result, or save it with --write
  test <file.irq>               run the file's test blocks
  verify <file.irq>             prove contracts with an SMT solver (z3, or IRQ_Z3)
  interpret <file.irq> <fn> [args...]   run a function in the interpreter
  run <file.irq> <fn> [args...]         compile through Rust and run a function
  emit-rust <file.irq>          print the generated Rust
  build [--bin] <file.irq> <out>        build a Rust library, or with --bin a program

Projects (a directory with irq.toml):
  check-project <dir>           check every module and the imports between them
  fetch <dir>                   download [dependencies] from git and write irq.lock
  run-project <dir> <module> <fn> [args...]
  test-project <dir>            run the test blocks of every module
  emit-rust-project <dir>

Web apps:
  web <new|check|routes|dev|serve|build|test|audit|...> <app>
                                run `irq web` alone for every web command

Other:
  prompt                        print the language guide written for language models
  lsp                           start the language server on stdin/stdout
  mcp                           start an MCP server for AI agents on stdin/stdout:
                                check, manifest (what code may do), sandboxed run
  --version                     print the version
  --help                        print this help

Every command except --help, --version and prompt prints JSON.
Guide: docs/guide.md
";

const LLM_GUIDE: &str = include_str!("../../../docs/llm/irq-llm-guide.md");

/// Compiles the module with a generated `main` and runs `function` with `args`.
/// The program prints one JSON line; its exit code is 0 (ok), 1 (declared error),
/// 2 (bad arguments) or 3 (runtime trap).
fn run_function(
    module: &irq_hir::Module,
    function: &str,
    args: &[String],
    sources: &SourceMap,
) -> ExitCode {
    let generated = match irq_codegen_rust::emit_runner(module, function) {
        Ok(code) => code,
        Err(error) => {
            emit_error(
                &[Diagnostic::error(
                    codes::CODEGEN_ERROR,
                    "codegen_error",
                    error.to_string(),
                )],
                sources,
            );
            return ExitCode::FAILURE;
        }
    };
    compile_and_run(generated, args, sources)
}

/// Compiles generated Rust with a `main` and runs it, forwarding its JSON output
/// and exit code.
fn compile_and_run(generated: String, args: &[String], sources: &SourceMap) -> ExitCode {
    let work = env::temp_dir().join(format!("irq_run_{}", std::process::id()));
    if let Err(error) = fs::create_dir_all(&work) {
        emit_error(
            &[Diagnostic::error(
                codes::IO_ERROR,
                "io_error",
                format!("cannot create work dir: {error}"),
            )],
            sources,
        );
        return ExitCode::FAILURE;
    }
    let source_path = work.join("main.rs");
    let binary_path = work.join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let result = (|| {
        fs::write(&source_path, generated)
            .map_err(|e| (codes::IO_ERROR, "io_error", e.to_string()))?;
        let compile = Command::new("rustc")
            .arg("--edition")
            .arg("2021")
            .arg("-C")
            .arg("opt-level=1")
            .arg(&source_path)
            .arg("-o")
            .arg(&binary_path)
            .output()
            .map_err(|e| (codes::RUSTC_UNAVAILABLE, "rustc_unavailable", e.to_string()))?;
        if !compile.status.success() {
            return Err((
                codes::RUSTC_ERROR,
                "rustc_error",
                String::from_utf8_lossy(&compile.stderr).into_owned(),
            ));
        }
        run_with_timeout(&binary_path, args)
            .map_err(|e| (codes::IO_ERROR, "io_error", e.to_string()))
    })();
    let _ = fs::remove_dir_all(&work);
    match result {
        Ok(None) => {
            println!(
                "{{\"status\":\"timeout\",\"seconds\":{}}}",
                run_timeout().as_secs()
            );
            ExitCode::from(4)
        }
        Ok(Some(output)) => {
            print!("{}", String::from_utf8_lossy(&output.stdout));
            ExitCode::from(output.status.code().unwrap_or(3).clamp(0, 255) as u8)
        }
        Err((code, kind, message)) => {
            emit_error(&[Diagnostic::error(code, kind, message)], sources);
            ExitCode::FAILURE
        }
    }
}

/// `irq interpret`: runs a function with the reference interpreter (no `rustc`).
/// Same JSON and exit codes as `irq run`.
fn interpret(module: &irq_hir::Module, function: &str, args: &[String]) -> ExitCode {
    use irq_interp::{Outcome, Trap, Value};
    let usage = |message: String| {
        println!("{{\"status\":\"usage_error\",\"message\":{message:?}}}");
        ExitCode::from(2)
    };
    let values = match irq_interp::arguments(module, function, args) {
        Ok(values) => values,
        Err(message) => return usage(message),
    };
    // The JSON `irq run` prints (the same encoder as `encode_json`); a
    // capability, which has no JSON, is `null`.
    fn json(value: &Value) -> String {
        match value {
            Value::Cap(_) | Value::Opt(None) => "null".into(),
            Value::Opt(Some(inner)) => json(inner),
            other => irq_interp::encode_json(other),
        }
    }
    match irq_interp::call(module, function, values, 100_000_000) {
        Outcome::Ok(value) => {
            println!("{{\"status\":\"ok\",\"value\":{}}}", json(&value));
            ExitCode::SUCCESS
        }
        Outcome::Err(failure) => {
            let message = failure.message.map_or_else(String::new, |m| {
                format!(",\"message\":{}", irq_interp::encode_json(&Value::Str(m)))
            });
            println!(
                "{{\"status\":\"err\",\"error\":{:?}{message}}}",
                failure.tag
            );
            ExitCode::from(1)
        }
        Outcome::Trap(Trap::Unsupported(what)) => {
            usage(format!("not supported by the interpreter: {what}"))
        }
        Outcome::Trap(trap) => {
            println!("{{\"status\":\"trap\",\"trap\":\"{trap:?}\"}}");
            ExitCode::from(3)
        }
    }
}

/// `irq verify`: proves or refutes contracts with an SMT solver; prints one JSON
/// object. Exit code 1 when a contract is refuted.
fn verify_contracts(module: &irq_hir::Module) -> ExitCode {
    let solver = irq_verify::Solver::discover();
    // A counterexample through a loop or a call is reported only when running
    // the function on it really breaks a contract.
    let confirm = |name: &str, inputs: &[(String, String)]| {
        let Some(function) = module.functions.iter().find(|f| f.name == name) else {
            return false;
        };
        let mut args = Vec::new();
        for (parameter, ty) in &function.parameters {
            let Some((_, text)) = inputs.iter().find(|(n, _)| n == parameter) else {
                return false;
            };
            args.push(match ty {
                irq_hir::Type::Bool => irq_interp::Value::Bool(text == "true"),
                _ => match text.parse::<i128>() {
                    Ok(n) => irq_interp::Value::Int(n),
                    Err(_) => return false,
                },
            });
        }
        matches!(
            irq_interp::call(module, name, args, 10_000_000),
            irq_interp::Outcome::Trap(irq_interp::Trap::ContractViolation)
        )
    };
    let reports = irq_verify::verify_with(module, &solver, &confirm);
    let mut refuted = false;
    let functions: Vec<String> = reports
        .iter()
        .map(|r| {
            let detail = match &r.verdict {
                irq_verify::Verdict::Proven if r.obligations == 0 => {
                    "\"verdict\":\"no_contracts\"".to_owned()
                }
                irq_verify::Verdict::Proven => "\"verdict\":\"proven\"".to_owned(),
                irq_verify::Verdict::Refuted {
                    obligation,
                    counterexample,
                } => {
                    refuted = true;
                    let values: Vec<String> = counterexample
                        .iter()
                        .map(|(name, value)| format!("{name:?}:{value:?}"))
                        .collect();
                    format!(
                        "\"verdict\":\"refuted\",\"obligation\":{obligation:?},\"counterexample\":{{{}}}",
                        values.join(",")
                    )
                }
                irq_verify::Verdict::Unknown(reason) => {
                    format!("\"verdict\":\"unknown\",\"reason\":{reason:?}")
                }
            };
            format!(
                "{{\"function\":{:?},\"obligations\":{},{detail}}}",
                r.name, r.obligations
            )
        })
        .collect();
    println!(
        "{{\"status\":\"{}\",\"kind\":\"verify\",\"solver\":{},\"functions\":[{}]}}",
        if refuted { "refuted" } else { "ok" },
        solver.available(),
        functions.join(",")
    );
    if refuted {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// Wall-clock limit for `irq run`: `IRQ_TIMEOUT_SECONDS`, default 10.
fn run_timeout() -> std::time::Duration {
    let seconds = env::var("IRQ_TIMEOUT_SECONDS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|s| *s > 0)
        .unwrap_or(10);
    std::time::Duration::from_secs(seconds)
}

/// Runs the program; `None` means it was killed for exceeding the time limit.
fn run_with_timeout(
    binary: &Path,
    args: &[String],
) -> std::io::Result<Option<std::process::Output>> {
    use std::process::Stdio;
    let mut child = Command::new(binary)
        .args(args)
        // A program reads stdin and writes stderr only through the `Stdin` and
        // `Stderr` capabilities it declares; the time limit still applies.
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()?;
    // Drain stdout on a thread so a chatty program cannot block on a full pipe.
    let mut stdout = child.stdout.take().expect("piped stdout");
    let reader = std::thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stdout, &mut buffer);
        buffer
    });
    let deadline = std::time::Instant::now() + run_timeout();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    let stdout = reader.join().unwrap_or_default();
    Ok(status.map(|status| std::process::Output {
        status,
        stdout,
        stderr: Vec::new(),
    }))
}

fn build_rust(
    module: &irq_hir::Module,
    output: &str,
    program: bool,
    sources: &SourceMap,
) -> ExitCode {
    let emitted = if program {
        irq_codegen_rust::emit_program(module)
    } else {
        irq_codegen_rust::emit(module)
    };
    let generated = match emitted {
        Ok(code) => code,
        Err(error) => {
            emit_error(
                &[Diagnostic::error(
                    codes::CODEGEN_ERROR,
                    "codegen_error",
                    error.to_string(),
                )],
                sources,
            );
            return ExitCode::FAILURE;
        }
    };
    let temp_source = env::temp_dir().join(format!("irq_{}_generated.rs", std::process::id()));
    let output_path = PathBuf::from(output);
    let output_dir = output_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = output_path
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("irq-output"))
        .to_string_lossy();
    let temp_output = output_dir.join(format!(
        ".{file_name}.irq-tmp-{}{}",
        std::process::id(),
        if program {
            std::env::consts::EXE_SUFFIX
        } else {
            ".rlib"
        }
    ));
    if let Err(error) = fs::write(&temp_source, generated) {
        emit_error(
            &[Diagnostic::error(
                codes::IO_ERROR,
                "io_error",
                format!("cannot write temporary source: {error}"),
            )],
            sources,
        );
        return ExitCode::FAILURE;
    }
    let mut rustc = Command::new("rustc");
    if program {
        // Warnings in generated code (unused helpers) are not the author's to fix.
        rustc.args(["--edition", "2021", "-C", "opt-level=2", "-A", "warnings"]);
    } else {
        rustc.args([
            "--crate-type",
            "lib",
            "--crate-name",
            "irq_generated",
            "-D",
            "warnings",
        ]);
    }
    let compile = rustc.arg(&temp_source).arg("-o").arg(&temp_output).output();
    let _ = fs::remove_file(&temp_source);
    match compile {
        Ok(result) if result.status.success() => match fs::rename(&temp_output, &output_path) {
            Ok(()) => {
                println!(
                    "{{\"status\":\"ok\",\"kind\":\"build\",\"target\":{:?},\"artifact\":{:?},\"module\":{:?}}}",
                    if program { "program" } else { "rust_library" },
                    output,
                    module.name
                );
                ExitCode::SUCCESS
            }
            Err(error) => {
                let _ = fs::remove_file(&temp_output);
                emit_error(
                    &[Diagnostic::error(
                        codes::ARTIFACT_COMMIT_ERROR,
                        "artifact_commit_error",
                        format!("cannot atomically publish artifact: {error}"),
                    )],
                    sources,
                );
                ExitCode::FAILURE
            }
        },
        Ok(result) => {
            let _ = fs::remove_file(&temp_output);
            emit_error(
                &[Diagnostic::error(
                    codes::RUSTC_ERROR,
                    "rustc_error",
                    String::from_utf8_lossy(&result.stderr).into_owned(),
                )],
                sources,
            );
            ExitCode::FAILURE
        }
        Err(error) => {
            emit_error(
                &[Diagnostic::error(
                    codes::RUSTC_UNAVAILABLE,
                    "rustc_unavailable",
                    error.to_string(),
                )],
                sources,
            );
            ExitCode::FAILURE
        }
    }
}

// ---------------------------------------------------------------- irq web

/// `irq web check|routes|build|serve <app-dir> ...` (framework phase W2).
fn web_command(args: &[String]) -> ExitCode {
    let usage = || {
        emit_error(
            &[Diagnostic::error(
                codes::INVALID_USAGE,
                "usage_error",
                "usage: irq web check <app> | irq web routes <app> | irq web build <app> <output> | irq web serve <app> [--port N] [--host ADDRESS] | irq web dev <app> [--port N] [--host ADDRESS] [--db FILE] [--uploads DIR] | irq web job <app> <name> [--db FILE] | irq web map <app> [feature] | irq web explain <app> <METHOD> <url> | irq web test <app> [--cover] | irq web audit <app> [--markdown] | irq web openapi <app> | irq web new <dir> | irq web add feature <app> <name> | irq web add route <app> <feature/path> [method] | irq web add admin <app>",
            )],
            &SourceMap::default(),
        );
        ExitCode::from(2)
    };
    let (Some(sub), Some(root)) = (args.get(2), args.get(3)) else {
        return usage();
    };
    // Scaffolding: no app to load first.
    let made = match (sub.as_str(), args.len()) {
        ("new", 4) => Some(irq_web::scaffold::new_app(Path::new(root))),
        ("add", 6) if root == "feature" => Some(irq_web::scaffold::add_feature(
            Path::new(&args[4]),
            &args[5],
        )),
        ("add", 6 | 7) if root == "route" => Some(irq_web::scaffold::add_route(
            Path::new(&args[4]),
            &args[5],
            args.get(6).map_or("get", String::as_str),
        )),
        ("add", 5) if root == "admin" => {
            return match irq_web::scaffold::add_admin(Path::new(&args[4])) {
                Ok((files, urls)) => {
                    let quote = |v: Vec<String>| {
                        v.iter()
                            .map(|x| format!("{x:?}"))
                            .collect::<Vec<_>>()
                            .join(",")
                    };
                    let files = files
                        .iter()
                        .map(|f| f.to_string_lossy().replace('\\', "/"))
                        .collect();
                    println!(
                        "{{\"status\":\"ok\",\"kind\":\"web_scaffold\",\"files\":[{}],\"urls\":[{}]}}",
                        quote(files),
                        quote(urls)
                    );
                    ExitCode::SUCCESS
                }
                Err(message) => {
                    emit_error(
                        &[Diagnostic::error(
                            codes::INVALID_USAGE,
                            "web_error",
                            message,
                        )],
                        &SourceMap::default(),
                    );
                    ExitCode::from(1)
                }
            };
        }
        ("new" | "add", _) => return usage(),
        _ => None,
    };
    if let Some(made) = made {
        return match made {
            Ok(files) => {
                let files: Vec<String> = files
                    .iter()
                    .map(|f| format!("{:?}", f.to_string_lossy().replace('\\', "/")))
                    .collect();
                println!(
                    "{{\"status\":\"ok\",\"kind\":\"web_scaffold\",\"files\":[{}]}}",
                    files.join(",")
                );
                ExitCode::SUCCESS
            }
            Err(message) => {
                emit_error(
                    &[Diagnostic::error(
                        codes::INVALID_USAGE,
                        "web_error",
                        message,
                    )],
                    &SourceMap::default(),
                );
                ExitCode::FAILURE
            }
        };
    }
    let valid = match sub.as_str() {
        "check" | "routes" => args.len() == 4,
        "build" => args.len() == 5,
        "serve" => args.len() >= 4,
        "dev" => args.len() >= 4,
        "job" => args.len() == 5 || (args.len() == 7 && args[5] == "--db"),
        "map" => args.len() == 4 || args.len() == 5,
        "explain" => args.len() == 6,
        "test" => args.len() == 4 || (args.len() == 5 && args[4] == "--cover"),
        "audit" => args.len() == 4 || (args.len() == 5 && args[4] == "--markdown"),
        "openapi" => args.len() == 4,
        _ => false,
    };
    if !valid {
        return usage();
    }
    let root = Path::new(root);
    if sub == "dev" {
        return web_dev(root, &args[4..]).unwrap_or_else(|()| usage());
    }
    if sub == "job" {
        let db = args.get(6).map(PathBuf::from);
        return match irq_web::dev::run_job_once(root, &args[4], db) {
            Ok(Ok(())) => {
                println!(
                    "{{\"status\":\"ok\",\"kind\":\"web_job\",\"job\":{:?}}}",
                    args[4]
                );
                ExitCode::SUCCESS
            }
            Ok(Err(why)) => {
                println!(
                    "{{\"status\":\"failed\",\"kind\":\"web_job\",\"job\":{:?},\"why\":{why:?}}}",
                    args[4]
                );
                ExitCode::FAILURE
            }
            Err(problems) => {
                web_diagnostics(root, &problems);
                ExitCode::FAILURE
            }
        };
    }
    let app = match irq_web::load(root) {
        Ok(app) => app,
        Err(problems) => {
            web_diagnostics(root, &problems);
            return ExitCode::FAILURE;
        }
    };
    match sub.as_str() {
        "check" => {
            // Warnings do not stop the app (a translation a language lacks).
            let warnings: Vec<String> = app
                .warnings
                .iter()
                .map(|w| {
                    format!(
                        "{{\"code\":{:?},\"kind\":{:?},\"file\":{},\"message\":{}}}",
                        w.code,
                        w.kind,
                        w.file.as_ref().map_or("null".to_owned(), |f| json_string(
                            &f.to_string_lossy().replace('\\', "/")
                        )),
                        json_string(&w.message)
                    )
                })
                .collect();
            println!(
                "{{\"status\":\"ok\",\"kind\":\"web_check\",\"app\":{:?},\"features\":{},\"routes\":{},\"checks\":[\"features\",\"route_files\",\"route_signatures\",\"error_statuses\",\"types\",\"effects\"],\"warnings\":[{}]}}",
                app.name,
                app.features.len(),
                app.routes.len(),
                warnings.join(",")
            );
            ExitCode::SUCCESS
        }
        "routes" => {
            println!("{}", irq_web::routes_json(&app));
            ExitCode::SUCCESS
        }
        "test" => web_test(&app, args.len() == 5),
        "openapi" => match irq_web::lower(&app) {
            Ok(modules) => {
                println!("{}", irq_web::openapi::openapi_json(&app, &modules));
                ExitCode::SUCCESS
            }
            Err(message) => {
                emit_error(
                    &[Diagnostic::error(
                        codes::CODEGEN_ERROR,
                        "web_error",
                        message,
                    )],
                    &SourceMap::default(),
                );
                ExitCode::FAILURE
            }
        },
        "audit" => match irq_web::lower(&app) {
            Ok(modules) => {
                let report = irq_web::audit::audit(&app, &modules);
                if args.len() == 5 {
                    print!("{}", irq_web::audit::audit_markdown(&app, &report));
                } else {
                    println!("{}", irq_web::audit::audit_json(&app, &report));
                }
                ExitCode::SUCCESS
            }
            Err(message) => {
                emit_error(
                    &[Diagnostic::error(
                        codes::CODEGEN_ERROR,
                        "web_error",
                        message,
                    )],
                    &SourceMap::default(),
                );
                ExitCode::FAILURE
            }
        },
        "map" | "explain" => {
            let answer = irq_web::lower(&app).and_then(|modules| {
                if sub == "map" {
                    irq_web::map_json(&app, &modules, args.get(4).map(String::as_str))
                } else {
                    irq_web::explain_json(&app, &modules, &args[4], &args[5])
                }
            });
            match answer {
                Ok(json) => {
                    println!("{json}");
                    ExitCode::SUCCESS
                }
                Err(message) => {
                    emit_error(
                        &[Diagnostic::error(
                            codes::INVALID_USAGE,
                            "web_error",
                            message,
                        )],
                        &SourceMap::default(),
                    );
                    ExitCode::FAILURE
                }
            }
        }
        "build" => match web_build(&app, Path::new(&args[4])) {
            Ok(()) => {
                println!(
                    "{{\"status\":\"ok\",\"kind\":\"build\",\"target\":\"web_server\",\"artifact\":{:?},\"app\":{:?}}}",
                    args[4], app.name
                );
                ExitCode::SUCCESS
            }
            Err(code) => code,
        },
        _ => web_serve(root, &app, &args[4..]).unwrap_or_else(|()| usage()),
    }
}

/// How `irq web serve` runs the app.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ServeMode {
    /// Native when a Rust toolchain (or a cached build) is there, else the interpreter.
    Auto,
    Native,
    Interpreted,
}

fn tool_works(tool: &str) -> bool {
    Command::new(tool)
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// What a native build of `app` depends on: the generated server, the static
/// files it embeds, the compiler's version and the platform. Equal keys mean
/// the cached binary is the one a build would produce.
fn serve_key(app: &irq_web::WebApp) -> Result<String, String> {
    use sha2::Digest;
    let modules = irq_web::lower(app)?;
    let generated = irq_web::emit_server(app, &modules)?;
    let mut hasher = sha2::Sha256::new();
    for part in [
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        if app.postgres.is_some() {
            "postgres"
        } else {
            "sqlite"
        },
    ] {
        hasher.update(part.as_bytes());
        hasher.update([0]);
    }
    hasher.update(generated.as_bytes());
    for file in &app.statics {
        let bytes = fs::read(app.root.join(&file.file))
            .map_err(|e| format!("{}: {e}", file.file.display()))?;
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    Ok(hasher
        .finalize()
        .iter()
        .take(12)
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// `irq web serve <app> [--native | --interpreted] [server options]`.
///
/// By default the app runs as a native server: built once with `rustc` and
/// kept in `<app>/.irq/serve/`, so the next start (and a machine with the
/// cached binary but no Rust) reuses it until the app changes. Without a
/// Rust toolchain and without a cached build, the interpreter serves the app
/// (no reloading: it is loaded once, like a built server).
fn web_serve(root: &Path, app: &irq_web::WebApp, args: &[String]) -> Result<ExitCode, ()> {
    let mut mode = ServeMode::Auto;
    let mut options = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--native" if mode == ServeMode::Auto => mode = ServeMode::Native,
            "--interpreted" if mode == ServeMode::Auto => mode = ServeMode::Interpreted,
            "--native" | "--interpreted" => return Err(()),
            _ => options.push(arg.clone()),
        }
    }
    let info = |fields: &str| eprintln!("{{\"level\":\"info\",\"event\":\"serve\",{fields}}}");
    let interpret = |reason: &str| {
        info(&format!("\"mode\":\"interpreter\",\"reason\":{reason:?}"));
        serve_interpreted(root, &options, false)
    };
    if mode == ServeMode::Interpreted {
        return interpret("--interpreted");
    }
    let key = match serve_key(app) {
        Ok(key) => key,
        Err(message) => {
            emit_error(
                &[Diagnostic::error(
                    codes::CODEGEN_ERROR,
                    "codegen_error",
                    message,
                )],
                &SourceMap::default(),
            );
            return Ok(ExitCode::FAILURE);
        }
    };
    let cache = root.join(".irq").join("serve");
    let binary = cache.join(format!("server-{key}{}", std::env::consts::EXE_SUFFIX));
    let mut built = false;
    if !binary.is_file() {
        let native = app_needs_cargo(app);
        let toolchain = tool_works("rustc") && (!native || tool_works("cargo"));
        if !toolchain && mode == ServeMode::Auto {
            return interpret(if native {
                "no rustc and cargo, and no cached build"
            } else {
                "no rustc, and no cached build"
            });
        }
        if let Err(e) = fs::create_dir_all(&cache) {
            emit_error(
                &[Diagnostic::error(
                    codes::IO_ERROR,
                    "io_error",
                    format!("{}: {e}", cache.display()),
                )],
                &SourceMap::default(),
            );
            return Ok(ExitCode::FAILURE);
        }
        let stem = format!("building-{}", std::process::id());
        let partial = cache.join(format!("{stem}{}", std::env::consts::EXE_SUFFIX));
        // This build's own files: the binary, and on Windows the `.pdb` beside it.
        let clean_up = || {
            if let Ok(entries) = fs::read_dir(&cache) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name == stem || name.starts_with(&format!("{stem}.")) {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
        };
        if let Err(code) = web_build(app, &partial) {
            clean_up();
            return Ok(code);
        }
        let _ = fs::rename(&partial, &binary);
        clean_up();
        // Older builds of this app are no use any more.
        if let Ok(entries) = fs::read_dir(&cache) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with("server-") && entry.path() != binary {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        built = true;
    }
    info(&format!(
        "\"mode\":\"native\",\"build\":{:?},\"binary\":{:?}",
        if built { "built" } else { "cached" },
        binary.display().to_string()
    ));
    let mut server = Command::new(&binary);
    server.args(&options);
    // On Unix the server takes this process's place, so signals (Ctrl+C,
    // systemd stopping it) reach it directly.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let error = server.exec();
        emit_error(
            &[Diagnostic::error(
                codes::IO_ERROR,
                "io_error",
                format!("{}: {error}", binary.display()),
            )],
            &SourceMap::default(),
        );
        Ok(ExitCode::FAILURE)
    }
    #[cfg(not(unix))]
    Ok(match server.status() {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    })
}

/// Whether the native build of `app` goes through cargo (a database, mail,
/// HTTP or images) rather than plain `rustc`.
fn app_needs_cargo(app: &irq_web::WebApp) -> bool {
    irq_web::lower(app).is_ok_and(|modules| irq_web::needs_native(app, &modules))
}

/// `irq web dev`: the interpreter serves the app and reloads it when files change.
/// Diagnostics go to stdout as JSON (like `irq web check`); the request log and
/// `listening on ...` go to stderr, as with the built server.
fn web_dev(root: &Path, options: &[String]) -> Result<ExitCode, ()> {
    serve_interpreted(root, options, true)
}

/// The interpreter serves the app; `watch` reloads it when files change.
fn serve_interpreted(root: &Path, options: &[String], watch: bool) -> Result<ExitCode, ()> {
    let mut port = None;
    let mut host = String::from("127.0.0.1");
    let mut db = None;
    let mut uploads = None;
    let mut i = 0;
    while i < options.len() {
        match (options[i].as_str(), options.get(i + 1)) {
            ("--port", Some(p)) => port = Some(p.parse().map_err(|_| ())?),
            ("--host", Some(h)) => host = h.clone(),
            ("--db", Some(d)) => db = Some(PathBuf::from(d)),
            ("--uploads", Some(d)) => uploads = Some(PathBuf::from(d)),
            _ => return Err(()),
        }
        i += 2;
    }
    let report_root = root.to_owned();
    let report = move |problems: &[irq_web::WebDiagnostic]| {
        if problems.is_empty() {
            eprintln!(
                "{{\"level\":\"info\",\"event\":\"loaded\",\"mode\":\"interpreter\",\"reload\":{watch}}}"
            );
        } else {
            web_diagnostics(&report_root, problems);
        }
    };
    match irq_web::dev::serve(root, &host, port, db, uploads, watch, report) {
        Ok(()) => Ok(ExitCode::SUCCESS),
        Err(problems) => {
            web_diagnostics(root, &problems);
            Ok(ExitCode::FAILURE)
        }
    }
}

/// Generates the server and compiles it with `rustc` into `output`.
fn web_build(app: &irq_web::WebApp, output: &Path) -> Result<(), ExitCode> {
    let fail = |code: &'static str, kind: &'static str, message: String| {
        emit_error(
            &[Diagnostic::error(code, kind, message)],
            &SourceMap::default(),
        );
        ExitCode::FAILURE
    };
    let modules =
        irq_web::lower(app).map_err(|m| fail(codes::CODEGEN_ERROR, "codegen_error", m))?;
    let generated = irq_web::emit_server(app, &modules)
        .map_err(|m| fail(codes::CODEGEN_ERROR, "codegen_error", m))?;
    if irq_web::needs_native(app, &modules) {
        return cargo_build_server(&generated, output, app.postgres.is_some())
            .map_err(|(code, kind, message)| fail(code, kind, message));
    }
    let source = env::temp_dir().join(format!("irq_web_{}_server.rs", std::process::id()));
    fs::write(&source, generated).map_err(|e| fail(codes::IO_ERROR, "io_error", e.to_string()))?;
    let compile = Command::new("rustc")
        .args(["--edition", "2021", "-C", "opt-level=2", "-A", "warnings"])
        .arg(&source)
        .arg("-o")
        .arg(output)
        .output();
    let _ = fs::remove_file(&source);
    match compile {
        Ok(result) if result.status.success() => Ok(()),
        Ok(result) => Err(fail(
            codes::RUSTC_ERROR,
            "rustc_error",
            String::from_utf8_lossy(&result.stderr).into_owned(),
        )),
        Err(e) => Err(fail(
            codes::RUSTC_UNAVAILABLE,
            "rustc_unavailable",
            e.to_string(),
        )),
    }
}

/// `Cargo.toml` of a server with a database: SQLite comes from rusqlite.
const SERVER_MANIFEST: &str = "[package]\nname = \"irq_server\"\nversion = \"0.0.0\"\nedition = \"2021\"\npublish = false\n\n[dependencies]\nrusqlite = { version = \"=0.39.0\", features = [\"bundled\"] }\nargon2 = \"=0.6.0\"\nsha2 = \"=0.11.2\"\ngetrandom = \"=0.4.3\"\nureq = { version = \"=3.5.2\", default-features = false, features = [\"rustls\"] }\nrustls = { version = \"=0.23.46\", default-features = false, features = [\"ring\", \"std\", \"tls12\", \"logging\"] }\nwebpki-roots = \"=1.0.12\"\nimage = { version = \"=0.25.9\", default-features = false, features = [\"png\", \"jpeg\"] }\npostgres = { version = \"=0.19.14\", optional = true }\ntokio-postgres-rustls = { version = \"=0.14.0\", features = [\"ring\", \"webpki-roots\"], optional = true }\n\n[features]\npostgres = [\"dep:postgres\", \"dep:tokio-postgres-rustls\"]\n\n[profile.release]\nopt-level = 2\n\n[workspace]\n";

/// The exact dependency versions of that build (they compile with this
/// project's minimum Rust). `--locked` makes cargo use them.
const SERVER_LOCK: &str = include_str!("web_server.lock");

/// Builds a server that uses the database with cargo: the generated program is
/// `src/main.rs` of a small project. Its target directory is kept between
/// builds (in the system temporary directory), so SQLite compiles once.
fn cargo_build_server(
    generated: &str,
    output: &Path,
    postgres: bool,
) -> Result<(), (&'static str, &'static str, String)> {
    let io = |e: std::io::Error| (codes::IO_ERROR, "io_error", e.to_string());
    let project = env::temp_dir().join(format!("irq_web_{}_project", std::process::id()));
    let _ = fs::remove_dir_all(&project);
    fs::create_dir_all(project.join("src")).map_err(io)?;
    // Builds share the target directory (dependencies compile once), so each
    // build names its binary itself: two builds at once must not copy each
    // other's executable.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let bin = format!(
        "irq_server_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    );
    fs::write(
        project.join("Cargo.toml"),
        format!("{SERVER_MANIFEST}\n[[bin]]\nname = \"{bin}\"\npath = \"src/main.rs\"\n"),
    )
    .map_err(io)?;
    fs::write(project.join("Cargo.lock"), SERVER_LOCK).map_err(io)?;
    fs::write(
        project.join("src").join("main.rs"),
        format!("#![allow(warnings)]\n{generated}"),
    )
    .map_err(io)?;
    let target = env::temp_dir().join("irq-web-target");
    let result = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .args([
            "build",
            "--release",
            "--locked",
            "--quiet",
            "--manifest-path",
        ])
        .arg(project.join("Cargo.toml"))
        .args(if postgres {
            &["--features", "postgres"][..]
        } else {
            &[][..]
        })
        .arg("--target-dir")
        .arg(&target)
        .output();
    let _ = fs::remove_dir_all(&project);
    match result {
        Ok(r) if r.status.success() => {
            let built = target
                .join("release")
                .join(format!("{bin}{}", env::consts::EXE_SUFFIX));
            let copied = fs::copy(&built, output).map(|_| ()).map_err(io);
            let _ = fs::remove_file(&built);
            copied
        }
        Ok(r) => Err((
            codes::RUSTC_ERROR,
            "cargo_error",
            String::from_utf8_lossy(&r.stderr).into_owned(),
        )),
        Err(e) => Err((
            codes::RUSTC_UNAVAILABLE,
            "cargo_unavailable",
            format!("an app with a database is built with cargo: {e}"),
        )),
    }
}

/// Prints web-app problems as standard diagnostics with file labels.
fn web_diagnostics(root: &Path, problems: &[irq_web::WebDiagnostic]) {
    let mut sources = SourceMap::default();
    let mut ids: std::collections::BTreeMap<PathBuf, irq_diagnostics::FileId> =
        std::collections::BTreeMap::new();
    let mut diagnostics = Vec::new();
    for p in problems {
        let diagnostic = Diagnostic::error(p.code, p.kind, p.message.clone());
        let labelled = match &p.file {
            Some(file) if root.join(file).is_file() => {
                let id = match ids.get(&**file) {
                    Some(id) => *id,
                    None => {
                        let text = fs::read_to_string(root.join(file))
                            .unwrap_or_default()
                            .replace("\r\n", "\n");
                        let id = sources.add_file(file.to_string_lossy().replace('\\', "/"), text);
                        ids.insert(file.to_path_buf(), id);
                        id
                    }
                };
                match (p.span, p.line) {
                    (Some((start, end)), _) => {
                        diagnostic.with_label(Label::primary(id, ByteSpan { start, end }, "here"))
                    }
                    (None, Some(line)) if line > 0 => {
                        add_line_label(diagnostic, &sources, id, line)
                    }
                    _ => diagnostic,
                }
            }
            Some(file) => Diagnostic::error(
                p.code,
                p.kind,
                format!(
                    "{}: {}",
                    file.to_string_lossy().replace('\\', "/"),
                    p.message
                ),
            ),
            None => diagnostic,
        };
        diagnostics.push(labelled);
    }
    emit_error(&diagnostics, &sources);
}

/// `irq web test`: every feature's IRQ tests, then its `tests.http.toml` cases,
/// all in the interpreter. With `--cover`, also the routes and declared errors
/// that no case reaches.
fn web_test(app: &irq_web::WebApp, cover: bool) -> ExitCode {
    let fail = |message: String| {
        emit_error(
            &[Diagnostic::error(
                codes::TYPE_EXPRESSION,
                "web_error",
                message,
            )],
            &SourceMap::default(),
        );
        ExitCode::FAILURE
    };
    let (modules, tests) = match irq_web::lower_with_tests(app) {
        Ok(lowered) => lowered,
        Err(message) => return fail(message),
    };
    let mut host = irq_web::dev::host();
    let mut results: Vec<TestResult> = tests
        .iter()
        .map(|t| {
            if t.fresh_db {
                let failure = match irq_web::testing::run_db_test(app, &modules, t, TEST_STEPS) {
                    Ok(irq_interp::Outcome::Ok(_)) => None,
                    Ok(irq_interp::Outcome::Err(tag)) => Some(format!("returned err({tag})")),
                    Ok(irq_interp::Outcome::Trap(irq_interp::Trap::AssertionFailed)) => {
                        Some("an assert was false".to_owned())
                    }
                    Ok(irq_interp::Outcome::Trap(trap)) => Some(format!("trapped: {trap:?}")),
                    Err(e) => Some(format!("no fresh database: {e}")),
                };
                return TestResult {
                    name: t.name.clone(),
                    kind: "irq",
                    file: Some(t.file.to_string_lossy().replace('\\', "/")),
                    line: t.line,
                    failure,
                };
            }
            run_irq_test(
                &modules,
                t.feature,
                &t.name,
                &t.function,
                t.line,
                Some(t.file.to_string_lossy().replace('\\', "/")),
                Some(&mut host),
            )
        })
        .collect();
    let plain = match irq_web::lower(app) {
        Ok(plain) => plain,
        Err(message) => return fail(message),
    };
    let (cases, uncovered) = match irq_web::testing::run_http_cases(app, &plain) {
        Ok(ran) => ran,
        Err(problems) => {
            web_diagnostics(&app.root, &problems);
            return ExitCode::FAILURE;
        }
    };
    results.extend(cases.into_iter().map(|c| TestResult {
        name: c.name,
        kind: "http",
        file: Some(c.file.to_string_lossy().replace('\\', "/")),
        line: c.line,
        failure: c.failure,
    }));
    let coverage = cover.then(|| {
        uncovered
            .iter()
            .map(|u| {
                format!(
                    "{{\"route\":{},\"file\":{},\"missing\":[{}]}}",
                    json_string(&u.route),
                    json_string(&u.file.to_string_lossy().replace('\\', "/")),
                    u.missing
                        .iter()
                        .map(|m| json_string(m))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            })
            .collect::<Vec<_>>()
    });
    test_report_with(&results, coverage)
}

/// One test's outcome, for `irq test` and `irq web test`.
struct TestResult {
    name: String,
    kind: &'static str,
    file: Option<String>,
    line: usize,
    /// `None` when it passed.
    failure: Option<String>,
}

/// Interpreter steps one test may take.
const TEST_STEPS: u64 = 50_000_000;

/// Runs one IRQ test (a lowered `__test_<i>` function in `modules[index]`).
fn run_irq_test(
    modules: &[irq_hir::Module],
    index: usize,
    name: &str,
    function: &str,
    line: usize,
    file: Option<String>,
    host: Option<&mut dyn irq_interp::DbHost>,
) -> TestResult {
    let outcome = match host {
        Some(host) => {
            irq_interp::call_with_db(modules, index, function, Vec::new(), TEST_STEPS, host)
        }
        None => irq_interp::call_in(modules, index, function, Vec::new(), TEST_STEPS),
    };
    let failure = match outcome {
        irq_interp::Outcome::Ok(_) => None,
        irq_interp::Outcome::Err(tag) => Some(format!("returned err({tag})")),
        irq_interp::Outcome::Trap(irq_interp::Trap::AssertionFailed) => {
            Some("an assert was false".to_owned())
        }
        irq_interp::Outcome::Trap(trap) => Some(format!("trapped: {trap:?}")),
    };
    TestResult {
        name: name.to_owned(),
        kind: "irq",
        file,
        line,
        failure,
    }
}

/// Prints the results as JSON; fails when any test failed.
fn test_report(results: &[TestResult]) -> ExitCode {
    test_report_with(results, None)
}

/// Like `test_report`, with an `uncovered` list when coverage was asked for.
fn test_report_with(results: &[TestResult], uncovered: Option<Vec<String>>) -> ExitCode {
    let failed = results.iter().filter(|r| r.failure.is_some()).count();
    let rows: Vec<String> = results
        .iter()
        .map(|r| {
            let mut row = format!(
                "{{\"name\":{},\"kind\":\"{}\",\"line\":{}",
                json_string(&r.name),
                r.kind,
                r.line
            );
            if let Some(file) = &r.file {
                row.push_str(&format!(",\"file\":{}", json_string(file)));
            }
            match &r.failure {
                None => row.push_str(",\"status\":\"passed\"}"),
                Some(why) => row.push_str(&format!(
                    ",\"status\":\"failed\",\"reason\":{}}}",
                    json_string(why)
                )),
            }
            row
        })
        .collect();
    let uncovered = uncovered
        .map(|rows| format!(",\"uncovered\":[{}]", rows.join(",")))
        .unwrap_or_default();
    println!(
        "{{\"status\":\"{}\",\"kind\":\"test\",\"passed\":{},\"failed\":{failed},\"tests\":[{}]{uncovered}}}",
        if failed == 0 { "ok" } else { "failed" },
        results.len() - failed,
        rows.join(",")
    );
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// A JSON string literal.
fn json_string(text: &str) -> String {
    irq_interp::encode_json(&irq_interp::Value::Str(text.to_owned()))
}
