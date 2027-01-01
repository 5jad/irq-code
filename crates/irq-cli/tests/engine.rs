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

fn run_project(dir: &std::path::Path, args: &[&str]) -> Value {
    let root = root();
    let mut all = vec![
        "run-project".to_owned(),
        root.join("irq-ai/engine").to_str().unwrap().to_owned(),
    ];
    all.extend(args.iter().map(|a| (*a).to_owned()));
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .current_dir(dir)
        .args(&all)
        .env("IRQ_TIMEOUT_SECONDS", "300")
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
fn the_gradient_matches_finite_differences_for_every_parameter() {
    let dir = std::env::temp_dir();
    let gap = run_project(&dir, &["train", "gradient_check", "1"]);
    assert_eq!(gap["status"], "ok", "{gap}");
    assert!(gap["value"].as_f64().unwrap() < 1e-6, "{gap}");
    // The loss of a mixture with the memory, as `memory.fit_beside` trains.
    let mixed = run_project(
        &dir,
        &[
            "train",
            "mixed_check",
            "1",
            "[0.5,0.0,0.9,0.2]",
            "[0.3,0.0,0.8,0.5]",
        ],
    );
    assert_eq!(mixed["status"], "ok", "{mixed}");
    assert!(mixed["value"].as_f64().unwrap() < 1e-6, "{mixed}");
}

#[test]
fn a_model_trained_in_irq_learns_arabic_and_runs_in_the_engine() {
    let dir = std::env::temp_dir().join(format!("irq_train_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let sentences = [
        "ذهب الولد إلى المدرسة صباحا",
        "قرأت البنت كتابا جميلا في البيت",
        "بغداد عاصمة العراق وأكبر مدنه",
        "يجري نهر دجلة في مدينة بغداد",
    ];
    let mut text = String::new();
    for i in 0..300 {
        text.push_str(sentences[i % sentences.len()]);
        text.push('\n');
    }
    std::fs::write(dir.join("text.txt"), text).unwrap();
    let d = dir.to_str().unwrap();
    let vocab = run_project(
        &dir,
        &[
            "train",
            "learn_vocab",
            d,
            "text.txt",
            "vocab.bin",
            "100000",
            "40",
            "320",
        ],
    );
    assert_eq!(vocab["status"], "ok", "{vocab}");
    let size = vocab["value"].as_u64().unwrap().to_string();
    let tokens = run_project(
        &dir,
        &[
            "train",
            "encode_corpus",
            d,
            "text.txt",
            "vocab.bin",
            &size,
            "tokens.bin",
        ],
    );
    assert_eq!(tokens["status"], "ok", "{tokens}");
    let back = run_project(
        &dir,
        &["train", "peek", d, "vocab.bin", &size, "tokens.bin", "12"],
    );
    assert!(
        back["value"].as_str().unwrap().contains("ذهب الولد"),
        "{back}"
    );
    let fit = run_project(
        &dir,
        &[
            "train",
            "fit",
            d,
            "tokens.bin",
            "model.bin",
            &size,
            "16",
            "1",
            "2",
            "32",
            "16",
            "2",
            "200",
            "0.01",
            "3",
            "false",
        ],
    );
    assert_eq!(fit["status"], "ok", "{fit}");
    // A uniform guess over the vocabulary costs ln(size) ≈ 5.7.
    assert!(fit["value"].as_f64().unwrap() < 2.0, "{fit}");
    let agree = run_project(&dir, &["train", "agree", d, "model.bin", "[1, 5, 9, 2, 7]"]);
    let pair = agree["value"].as_array().unwrap();
    assert!(
        (pair[0].as_f64().unwrap() - pair[1].as_f64().unwrap()).abs() < 1e-9,
        "{agree}"
    );
    let story = run_project(
        &dir,
        &[
            "llm",
            "generate",
            d,
            "model.bin",
            "vocab.bin",
            "ذهب",
            "16",
            "0.0",
            "0.9",
            "1",
        ],
    );
    assert_eq!(story["status"], "ok", "{story}");
    assert!(
        story["value"].as_str().unwrap().starts_with("ذهب"),
        "{story}"
    );
    // The narrator's memory beside the model: on held-out text the gated mix
    // predicts better than the model alone, and what is copied is traced.
    let orders = "[1,2,3,4,6,8]";
    let report = run_project(
        &dir,
        &[
            "memory",
            "evaluate",
            d,
            "model.bin",
            "tokens.bin",
            orders,
            "false",
            "4000",
        ],
    );
    assert_eq!(report["status"], "ok", "{report}");
    let value = &report["value"];
    let model = value["model"].as_f64().unwrap();
    let gated = value["gated"].as_f64().unwrap();
    assert!(gated < model, "{report}");
    // The running narrator of the text read so far, alone. The model knows
    // this repetitive text already, so the gate must at least not hurt.
    let sources = run_project(
        &dir,
        &[
            "memory",
            "evaluate_sources",
            d,
            "model.bin",
            "tokens.bin",
            "20",
            "true",
            "false",
            "",
            "",
            orders,
            "tables",
            "4000",
        ],
    );
    assert_eq!(sources["status"], "ok", "{sources}");
    assert!(
        sources["value"]["gated"].as_f64().unwrap()
            < sources["value"]["model"].as_f64().unwrap() + 0.01,
        "{sources}"
    );
    assert!(
        sources["value"]["near_share"].as_f64().unwrap() > 0.5,
        "{sources}"
    );
    // The suffix array, built and saved once, gives what the tables give. The
    // memory is the text before the held-out last 1%.
    let tokens = std::fs::read(dir.join("tokens.bin")).unwrap();
    let count = tokens.len() / 4;
    let held = count - count / 100;
    std::fs::write(dir.join("memory.bin"), &tokens[..held * 4]).unwrap();
    let saved = run_project(&dir, &["memory", "save_suffixes", d, "memory.bin"]);
    assert_eq!(saved["status"], "ok", "{saved}");
    let gated_with = |index: &str| {
        let r = run_project(
            &dir,
            &[
                "memory",
                "evaluate_from",
                d,
                "model.bin",
                "tokens.bin",
                "memory.bin",
                "1",
                orders,
                index,
                "false",
                "4000",
            ],
        );
        assert_eq!(r["status"], "ok", "{r}");
        r["value"]["gated"].as_f64().unwrap()
    };
    let tables = gated_with("tables");
    let suffixes = gated_with("suffixes");
    assert!((tables - suffixes).abs() < 1e-9, "{tables} {suffixes}");
    let gate = value["gate"].to_string();
    let spoken = run_project(
        &dir,
        &[
            "memory",
            "speak",
            d,
            "model.bin",
            "vocab.bin",
            "tokens.bin",
            "ذهب الولد",
            "16",
            "0.0",
            "1",
            orders,
            &gate,
            "false",
            "4",
        ],
    );
    assert_eq!(spoken["status"], "ok", "{spoken}");
    let sources = spoken["value"]["sources"].as_array().unwrap();
    assert!(!sources.is_empty(), "{spoken}");
    assert!(sources[0].as_str().unwrap().contains("الفقرة"), "{spoken}");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn the_engine_project_tests_pass() {
    let output = Command::new(env!("CARGO_BIN_EXE_irq"))
        .args([
            "test-project",
            root().join("irq-ai/engine").to_str().unwrap(),
        ])
        .output()
        .expect("irq runs");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["status"], "ok", "{report}");
}
