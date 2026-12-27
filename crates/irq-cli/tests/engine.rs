//! The IRQ AI inference engine (`irq-ai/engine/llm.irq`), compiled and run on a
//! tiny random model in the llama2.c format (`irq-ai/engine/testdata`).
//!
//! The expected tokens come from an independent reference implementation of the
//! same model (NumPy), run on the same files. They cover the tokenizer (merges,
//! Arabic through byte fallback), rotary positions, grouped key/value heads, the
//! key/value cache and a classifier not shared with the embedding.

use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn generate_ids(prompt: &str) -> Value {
    let root = root();
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .current_dir(root.join("irq-ai/engine/testdata"))
        .args([
            "run",
            root.join("irq-ai/engine/llm.irq").to_str().unwrap(),
            "generate_ids",
            ".",
            "tiny.bin",
            "tiny-tokenizer.bin",
            prompt,
            "20",
            "0.0",
            "0.9",
            "1",
        ])
        .env("IRQ_TIMEOUT_SECONDS", "120")
        .output()
        .expect("irq runs");
    serde_json::from_slice(&output.stdout).unwrap_or_else(|_| {
        panic!(
            "not JSON: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[test]
fn the_engine_matches_a_reference_implementation() {
    let english = generate_ids("hello");
    assert_eq!(english["status"], "ok", "{english}");
    assert_eq!(
        english["value"],
        serde_json::json!([
            1, 269, 264, 271, 267, 88, 10, 191, 208, 88, 135, 206, 206, 206, 206, 206, 10, 206,
            206, 206, 206
        ])
    );
    let arabic = generate_ids("عراق abc");
    assert_eq!(arabic["status"], "ok", "{arabic}");
    assert_eq!(
        arabic["value"],
        serde_json::json!([
            1, 259, 280, 219, 170, 220, 133, 268, 261, 262, 283, 289, 283, 283, 283, 283, 283, 283,
            283, 283, 283
        ])
    );
}

#[test]
fn the_engine_tests_pass() {
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .args([
            "test",
            root().join("irq-ai/engine/llm.irq").to_str().unwrap(),
        ])
        .output()
        .expect("irq runs");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["status"], "ok", "{report}");
}
