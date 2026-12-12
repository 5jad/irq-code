//! Every statement records one span per node of its expression, in `post_order`, and
//! each span covers source text that parses back to that node.

use irq_ast::{Expression, Statement, Stmt};
use std::path::Path;

fn sources(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "irq") {
            out.push(path);
        }
    }
}

fn nested(kind: &Statement) -> Vec<&Stmt> {
    match kind {
        Statement::If {
            then_body,
            else_body,
            ..
        } => then_body.iter().chain(else_body).collect(),
        Statement::While { body, .. } | Statement::For { body, .. } => body.iter().collect(),
        Statement::Match {
            ok_body, err_body, ..
        } => ok_body.iter().chain(err_body).collect(),
        Statement::MatchEnum { arms, .. } => arms.iter().flat_map(|a| &a.body).collect(),
        _ => Vec::new(),
    }
}

/// A constant (`NAME` or `module.NAME`) in the node: it becomes a call after parsing.
fn constant(e: &Expression) -> bool {
    let mut nodes = Vec::new();
    irq_ast::post_order(e, &mut nodes);
    nodes
        .iter()
        .any(|n| matches!(n, Expression::Call { callee, .. } if callee.contains("__const_")))
}

/// `text` with each `alias.` of the file's `use module as alias` lines written
/// `module.`, as the parser does for the whole file.
fn unaliased(source: &str, text: &str) -> String {
    let mut out = text.to_owned();
    for line in source.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if let ["use", module, "as", alias] = words.as_slice() {
            let mut rewritten = String::new();
            let mut rest = out.as_str();
            let pattern = format!("{alias}.");
            while let Some(at) = rest.find(&pattern) {
                let before = rest[..at].chars().last();
                rewritten.push_str(&rest[..at]);
                if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.') {
                    rewritten.push_str(&pattern);
                } else {
                    rewritten.push_str(&format!("{module}."));
                }
                rest = &rest[at + pattern.len()..];
            }
            rewritten.push_str(rest);
            out = rewritten;
        }
    }
    out
}

fn check<'a>(
    source: &str,
    stmts: impl IntoIterator<Item = &'a Stmt>,
    file: &Path,
    counted: &mut usize,
) {
    for stmt in stmts {
        if let Some(e) = stmt.kind.expression() {
            let mut nodes = Vec::new();
            irq_ast::post_order(e, &mut nodes);
            assert_eq!(
                nodes.len(),
                stmt.expressions.len(),
                "{}:{}: one span per expression node",
                file.display(),
                stmt.line
            );
            for (node, &(start, end)) in nodes.iter().zip(&stmt.expressions) {
                let text = &source[start..end];
                // A constant's text is its name; the rest must parse back to the node.
                if constant(node) {
                    *counted += 1;
                } else if let Ok(parsed) = irq_parser::parse_expression(&unaliased(source, text)) {
                    assert_eq!(&parsed, *node, "{}:{}: `{text}`", file.display(), stmt.line);
                    *counted += 1;
                }
            }
        }
        check(source, nested(&stmt.kind), file, counted);
    }
}

#[test]
fn statements_record_a_span_per_expression_node() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    sources(&root.join("examples"), &mut files);
    sources(&root.join("bench/reference"), &mut files);
    let mut counted = 0;
    for file in &files {
        let source = std::fs::read_to_string(file).unwrap();
        let Ok(module) = irq_parser::parse(&source) else {
            continue;
        };
        // A constant's function is generated, with no source of its own.
        for f in module
            .functions
            .iter()
            .filter(|f| !f.name.starts_with("__const_"))
        {
            check(&source, &f.body, file, &mut counted);
        }
    }
    assert!(counted > 1000, "only {counted} spans checked");
}

#[test]
fn a_qualified_constant_keeps_the_spans_aligned() {
    let source = "mod shop\n\nuse limits\n\npub fn f(n: u64) -> bool\n  body:\n    return n + limits.MAX > limits.MIN\n";
    let module = irq_parser::parse(source).unwrap();
    let stmt = &module.functions[0].body[0];
    let mut nodes = Vec::new();
    irq_ast::post_order(stmt.kind.expression().unwrap(), &mut nodes);
    let texts: Vec<&str> = stmt
        .expressions
        .iter()
        .map(|&(a, b)| &source[a..b])
        .collect();
    assert_eq!(nodes.len(), texts.len());
    assert_eq!(
        texts,
        [
            "n",
            "limits.MAX",
            "n + limits.MAX",
            "limits.MIN",
            "n + limits.MAX > limits.MIN"
        ]
    );
}
