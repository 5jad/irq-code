//! Every complete IRQ program shown in the user-facing documentation must
//! compile and already be in canonical `irq fmt` form, so the docs cannot drift
//! from the compiler. A complete program is a ```irq block starting with `mod`.

use std::path::{Path, PathBuf};
use std::process::Command;

const DOCUMENTS: &[&str] = &["README.md", "README.ar.md", "docs/guide.md"];

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn irq_blocks(markdown: &str) -> Vec<String> {
    let markdown = markdown.replace("\r\n", "\n");
    let mut blocks = Vec::new();
    let mut rest = markdown.as_str();
    while let Some(start) = rest.find("```irq\n") {
        let after = &rest[start + "```irq\n".len()..];
        let end = after.find("```").expect("unterminated ```irq block");
        blocks.push(after[..end].to_string());
        rest = &after[end..];
    }
    blocks
}

fn irq(args: &[&str], file: &Path) -> (bool, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .args(args)
        .arg(file)
        .output()
        .unwrap();
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

#[test]
fn documented_programs_compile_and_are_canonically_formatted() {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "irq_docs_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let mut checked = 0;
    for document in DOCUMENTS {
        let text = std::fs::read_to_string(repo_root().join(document))
            .unwrap_or_else(|e| panic!("{document}: {e}"));
        for (index, block) in irq_blocks(&text).into_iter().enumerate() {
            if !block.starts_with("mod ") {
                continue;
            }
            let file = dir.join(format!("example_{checked}.irq"));
            std::fs::write(&file, &block).unwrap();
            let (ok, out) = irq(&["check"], &file);
            assert!(
                ok,
                "{document} example #{index} does not compile:\n{block}\n{out}"
            );
            let (_, formatted) = irq(&["fmt"], &file);
            assert_eq!(
                formatted, block,
                "{document} example #{index} is not in `irq fmt` form"
            );
            checked += 1;
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        checked >= 15,
        "expected the docs to contain examples, found {checked}"
    );
}

/// The example programs and the benchmark's reference solutions are in
/// canonical `irq fmt` form too.
#[test]
fn examples_are_canonically_formatted() {
    let root = repo_root();
    let mut files = Vec::new();
    for dir in [
        "examples",
        "examples/cli",
        "examples/project/src",
        "bench/reference/irq",
    ] {
        for entry in std::fs::read_dir(root.join(dir)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "irq") {
                files.push(path);
            }
        }
    }
    assert!(files.len() > 40, "{}", files.len());
    for file in files {
        let output = Command::new(env!("CARGO_BIN_EXE_irq"))
            .arg("fmt")
            .arg(&file)
            .output()
            .unwrap();
        let text = std::fs::read_to_string(&file)
            .unwrap()
            .replace("\r\n", "\n");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            text,
            "{} is not in `irq fmt` form",
            file.display()
        );
    }
}
