use std::{
    env, fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

use irq_diagnostics::{ByteSpan, Diagnostic, Label, SourceMap, codes, render_json};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    let command = args.get(1).map(String::as_str).unwrap_or("");
    if command == "prompt" && args.len() == 2 {
        print!("{LLM_GUIDE}");
        return ExitCode::SUCCESS;
    }
    let valid_args = match command {
        "check" | "check-project" | "emit-rust" | "fmt" | "fix" => args.len() == 3,
        "build" => args.len() == 4,
        "run" => args.len() >= 4,
        _ => false,
    };
    if !valid_args {
        emit_error(
            &[Diagnostic::error(
                codes::INVALID_USAGE,
                "usage_error",
                "usage: irq <check|check-project|emit-rust|fmt|fix> <file.irq|project-dir> | irq build <file.irq> <output.rlib> | irq run <file.irq> <function> [args...] | irq prompt",
            )],
            &SourceMap::default(),
        );
        return ExitCode::from(2);
    }

    if command == "check-project" {
        return check_project(&args[2]);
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
        return apply_fixes(&source);
    }

    let module = match irq_parser::parse_all(&source) {
        Ok(module) => module,
        Err(errors) => {
            let diagnostics: Vec<_> = errors
                .into_iter()
                .map(|error| {
                    let diagnostic = Diagnostic::error(error.code, "parse_error", error.message);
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
        print!("{}", format_source(&source));
        return ExitCode::SUCCESS;
    }
    if let Err(errors) = irq_check::check(&module) {
        let diagnostics: Vec<_> = errors
            .into_iter()
            .map(|error| {
                let diagnostic = with_check_fix(
                    Diagnostic::error(error.code, "type_error", error.message),
                    error.fix,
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
        "build" => build_rust(&hir, &args[3], &sources),
        "run" => run_function(&hir, &args[3], &args[4..], &sources),
        _ => {
            println!(
                "{{\"status\":\"ok\",\"phase\":\"mvp_subset\",\"checks\":[\"syntax_subset\",\"scalar_types\",\"immutability\",\"return_types\",\"if_else_flow\",\"while_subset\",\"constant_zero_division\",\"constant_integer_range\",\"explicit_results\",\"exhaustive_match\",\"error_propagation\",\"contract_typing\",\"typed_hir_lowering\"],\"not_checked\":[\"contract_proofs\",\"effects\",\"for_loops\",\"break\",\"loop_invariants\",\"general_dataflow\",\"ownership_and_borrowing\",\"multi_module_resolution\"],\"backend\":\"rust_subset_available_via_emit-rust_and_build\",\"generated_runtime_guards\":[\"integer_overflow\",\"division_by_zero\",\"requires\",\"ensures\"],\"module\":{:?},\"functions\":{}}}",
                module.name,
                module.functions.len()
            );
            ExitCode::SUCCESS
        }
    }
}

fn check_project(root: &str) -> ExitCode {
    let project = match irq_project::load_project(root) {
        Ok(project) => project,
        Err(error) => {
            let mut sources = SourceMap::default();
            let kind = if error.relative_path.is_some() {
                "parse_error"
            } else {
                "project_error"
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
            return ExitCode::FAILURE;
        }
    };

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
        let file_id = sources.add_file(loaded.relative_path.to_string_lossy().into_owned(), source);
        match irq_check::check(&loaded.module) {
            Ok(()) => {
                if let Err(error) = irq_hir::lower(&loaded.module) {
                    diagnostics.push(Diagnostic::error(
                        codes::TYPE_EXPRESSION,
                        "hir_lowering_error",
                        format!("module `{}`: {error}", loaded.module.name),
                    ));
                }
            }
            Err(errors) => {
                diagnostics.extend(errors.into_iter().map(|error| {
                    let diagnostic = with_check_fix(
                        Diagnostic::error(error.code, "type_error", error.message),
                        error.fix,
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
        return ExitCode::FAILURE;
    }
    println!(
        "{{\"status\":\"ok\",\"kind\":\"project_check\",\"phase\":\"per_module_subset\",\"package\":{:?},\"modules\":{},\"not_checked\":[\"cross_module_resolution\",\"imports\",\"privacy\",\"contracts\",\"effects\"]}}",
        project.manifest.name,
        project.modules.len()
    );
    ExitCode::SUCCESS
}

/// Applies a stable whitespace-only format after parsing has established syntax validity.
fn format_source(source: &str) -> String {
    let normalized = source.replace("\r\n", "\n");
    let mut lines = Vec::new();
    let mut previous_blank = true;
    for raw in normalized.lines() {
        let line = trim_trailing_space_outside_literals(raw);
        let blank = line.trim().is_empty();
        if blank {
            if !previous_blank && !lines.is_empty() {
                lines.push(String::new());
            }
            previous_blank = true;
            continue;
        }
        let trimmed = line.trim_start();
        let top_level_function =
            line == trimmed && (trimmed.starts_with("fn ") || trimmed.starts_with("pub fn "));
        if top_level_function && !lines.is_empty() && !previous_blank {
            lines.push(String::new());
        }
        lines.push(line);
        previous_blank = false;
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    }
}

fn trim_trailing_space_outside_literals(line: &str) -> String {
    let mut quoted = false;
    let mut escaped = false;
    let mut last_significant_end = 0;
    for (offset, ch) in line.char_indices() {
        if quoted {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                quoted = false;
                last_significant_end = offset + ch.len_utf8();
            } else {
                last_significant_end = offset + ch.len_utf8();
            }
        } else if ch == '"' {
            quoted = true;
            last_significant_end = offset + ch.len_utf8();
        } else if ch == '#' {
            last_significant_end = line.trim_end().len();
            break;
        } else if !ch.is_whitespace() {
            last_significant_end = offset + ch.len_utf8();
        }
    }
    line[..last_significant_end].to_owned()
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
fn apply_fixes(source: &str) -> ExitCode {
    let mut current = source.to_owned();
    let mut applied = 0;
    let mut remaining = 0;
    for _ in 0..32 {
        let errors = match irq_parser::parse(&current) {
            Ok(module) => irq_check::check(&module).err().unwrap_or_default(),
            Err(_) => {
                remaining = 1;
                break;
            }
        };
        remaining = errors.len();
        let next = errors
            .iter()
            .filter_map(|error| error.fix.as_ref())
            .find_map(|fix| apply_fix(&current, fix));
        match next {
            Some(fixed) => {
                current = fixed;
                applied += 1;
            }
            None => break,
        }
    }
    print!("{current}");
    eprintln!("{{\"status\":\"fix\",\"applied\":{applied},\"remaining_errors\":{remaining}}}");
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
    let binary_path = work.join("program");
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
        Command::new(&binary_path)
            .args(args)
            .output()
            .map_err(|e| (codes::IO_ERROR, "io_error", e.to_string()))
    })();
    let _ = fs::remove_dir_all(&work);
    match result {
        Ok(output) => {
            print!("{}", String::from_utf8_lossy(&output.stdout));
            ExitCode::from(output.status.code().unwrap_or(3).clamp(0, 255) as u8)
        }
        Err((code, kind, message)) => {
            emit_error(&[Diagnostic::error(code, kind, message)], sources);
            ExitCode::FAILURE
        }
    }
}

fn build_rust(module: &irq_hir::Module, output: &str, sources: &SourceMap) -> ExitCode {
    let generated = match irq_codegen_rust::emit(module) {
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
    let temp_output = output_dir.join(format!(".{file_name}.irq-tmp-{}.rlib", std::process::id()));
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
    let compile = Command::new("rustc")
        .arg("--crate-type")
        .arg("lib")
        .arg("--crate-name")
        .arg("irq_generated")
        .arg("-D")
        .arg("warnings")
        .arg(&temp_source)
        .arg("-o")
        .arg(&temp_output)
        .output();
    let _ = fs::remove_file(&temp_source);
    match compile {
        Ok(result) if result.status.success() => match fs::rename(&temp_output, &output_path) {
            Ok(()) => {
                println!(
                    "{{\"status\":\"ok\",\"kind\":\"build\",\"target\":\"rust_library\",\"artifact\":{:?},\"module\":{:?}}}",
                    output, module.name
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
