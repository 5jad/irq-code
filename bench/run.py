#!/usr/bin/env python3
"""Evaluates candidate solutions for bench/tasks.json in IRQ, Python or Rust.

    python3 bench/run.py --lang irq --solutions bench/reference/irq
    python3 bench/run.py --lang python --solutions runs/<run>/python --json out.json

A solutions directory holds one file per task: <task>.irq, <task>.py or <task>.rs.
Every test runs in its own process with a timeout. Outcomes are normalized to
{"ok": value}, {"err": "Name"}, {"crash": "..."} or {"timeout": true} and compared
with the expected outcome. Only the standard library is used.

Language conventions (also stated in the generation prompts):
  * IRQ:    `pub fn name(...) -> T | err(A, B)`; errors are IRQ error values.
  * Python: `def name(...)`; an error is `raise ValueError("Name")`.
  * Rust:   `pub fn name(...) -> T` or `-> Result<T, &'static str>`; str returns are `String`.
"""
from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TASKS_PATH = Path(__file__).resolve().parent / "tasks.json"
LIMITS = {
    "u32": (0, 2**32 - 1),
    "u64": (0, 2**64 - 1),
    "i32": (-(2**31), 2**31 - 1),
    "i64": (-(2**63), 2**63 - 1),
}
RUST_SCALARS = {"u32": "u32", "u64": "u64", "i32": "i32", "i64": "i64", "bool": "bool", "str": "String"}


def rust_type(ty: str, param: bool = False) -> str:
    """Rust type for an IRQ type. Candidate Rust *parameters* of type str are `&str`."""
    if ty.startswith("list<"):
        return f"Vec<{rust_type(ty[5:-1])}>"
    if ty == "str" and param:
        return "&str"
    return RUST_SCALARS[ty]
TEST_TIMEOUT = float(os.environ.get("IRQ_BENCH_TIMEOUT", "3"))
COMPILE_TIMEOUT = 120


def load_tasks() -> list[dict]:
    return json.loads(TASKS_PATH.read_text())["tasks"]


def irq_binary() -> Path:
    built = ROOT / "target" / "release" / "irq"
    if not built.exists():
        subprocess.run(
            ["cargo", "build", "--release", "-q", "-p", "irq"], cwd=ROOT, check=True
        )
    return built


# ---------------------------------------------------------------- Rust harness
def rust_literal(value, ty: str, str_as_ref: bool = False) -> str:
    if ty.startswith("list<"):
        elem = ty[5:-1]
        if not value:
            return f"Vec::<{rust_type(elem)}>::new()"
        return "vec![" + ", ".join(rust_literal(v, elem) for v in value) + "]"
    if ty == "bool":
        return "true" if value else "false"
    if ty == "str":
        return json.dumps(value, ensure_ascii=False) if str_as_ref else f"String::from({json.dumps(value, ensure_ascii=False)})"
    return f"({value}{ty})"


RUST_PRELUDE = r"""
trait BenchOut { fn out(&self) -> String; }
impl BenchOut for i32 { fn out(&self) -> String { self.to_string() } }
impl BenchOut for i64 { fn out(&self) -> String { self.to_string() } }
impl BenchOut for u32 { fn out(&self) -> String { self.to_string() } }
impl BenchOut for u64 { fn out(&self) -> String { self.to_string() } }
impl BenchOut for bool { fn out(&self) -> String { self.to_string() } }
impl BenchOut for String {
    fn out(&self) -> String {
        let mut s = String::from("\"");
        for c in self.chars() {
            match c {
                '"' => s.push_str("\\\""),
                '\\' => s.push_str("\\\\"),
                // Every control character is escaped, so the line stays valid JSON.
                c if (c as u32) < 0x20 => s.push_str(&format!("\\u{:04x}", c as u32)),
                c => s.push(c),
            }
        }
        s.push('"');
        s
    }
}
impl<T: BenchOut> BenchOut for Vec<T> {
    fn out(&self) -> String { format!("[{}]", self.iter().map(|v| v.out()).collect::<Vec<_>>().join(",")) }
}
fn bench_ok<T: BenchOut>(v: T) { println!("{{\"ok\":{}}}", v.out()); }
fn bench_err(e: &str) { println!("{{\"err\":\"{}\"}}", e.replace('"', "")); }
fn bench_crash(m: &str) { println!("{{\"crash\":\"{}\"}}", m.replace('"', "")); }
"""


def rust_main(task: dict, call_for, outcome_for, str_as_ref: bool = False) -> str:
    arms = []
    for index, test in enumerate(task["tests"]):
        args = ", ".join(
            rust_literal(v, ty, str_as_ref) for v, (_, ty) in zip(test["args"], task["params"])
        )
        arms.append(
            f"        {index} => {{ let r = std::panic::catch_unwind(|| {call_for(args)}); "
            f"match r {{ Ok(v) => {{ {outcome_for('v')} }}, Err(_) => bench_crash(\"panic\") }} }}"
        )
    return (
        RUST_PRELUDE
        + "fn main() {\n    std::panic::set_hook(Box::new(|_| {}));\n"
        + "    let which: usize = std::env::args().nth(1).unwrap().parse().unwrap();\n"
        + "    match which {\n"
        + "\n".join(arms)
        + "\n        _ => bench_crash(\"no such test\"),\n    }\n}\n"
    )


def compile_rust(source: str, work: Path) -> tuple[Path | None, str]:
    src = work / "main.rs"
    src.write_text(source)
    exe = work / "main"
    try:
        proc = subprocess.run(
            ["rustc", "--edition", "2021", "-C", "opt-level=2", "-C", "overflow-checks=on",
             "-A", "warnings", str(src), "-o", str(exe)],
            capture_output=True, text=True, timeout=COMPILE_TIMEOUT,
        )
    except subprocess.TimeoutExpired:
        return None, "rustc timed out"
    if proc.returncode != 0:
        return None, proc.stderr[-4000:]
    return exe, ""


def run_indexed(exe_cmd: list[str], index: int) -> dict:
    try:
        proc = subprocess.run(
            exe_cmd + [str(index)], capture_output=True, text=True, timeout=TEST_TIMEOUT
        )
    except subprocess.TimeoutExpired:
        return {"timeout": True}
    line = proc.stdout.strip().splitlines()[-1:] or [""]
    try:
        return json.loads(line[0])
    except json.JSONDecodeError:
        return {"crash": (proc.stderr or proc.stdout)[-300:] or f"exit {proc.returncode}"}


# ---------------------------------------------------------------- languages
def prepare_irq(task: dict, path: Path, work: Path):
    irq = irq_binary()
    check = subprocess.run([str(irq), "check", str(path)], capture_output=True, text=True)
    if check.returncode != 0:
        return None, check.stdout.strip() or check.stderr.strip()
    emitted = subprocess.run([str(irq), "emit-rust", str(path)], capture_output=True, text=True)
    if emitted.returncode != 0:
        return None, emitted.stdout.strip()
    name = task["name"]
    # Judge the signature the candidate actually wrote, so an infallible candidate
    # for a fallible task still runs (and its traps count as failures).
    if f"fn __irq_{name}(" not in emitted.stdout:
        return None, f"no function named `{name}`"
    candidate_fallible = "Result<Result<" in emitted.stdout.split(f"fn __irq_{name}(", 1)[1].split("{", 1)[0]
    if candidate_fallible:
        outcome = lambda v: (  # noqa: E731
            f"match {v} {{ Ok(Ok(x)) => bench_ok(x), Ok(Err(e)) => bench_err(&format!(\"{{:?}}\", e)), "
            f"Err(t) => bench_crash(&format!(\"trap {{:?}}\", t)) }}"
        )
    else:
        outcome = lambda v: (  # noqa: E731
            f"match {v} {{ Ok(x) => bench_ok(x), Err(t) => bench_crash(&format!(\"trap {{:?}}\", t)) }}"
        )
    source = emitted.stdout + rust_main(task, lambda a: f"__irq_{name}({a})", outcome)
    exe, diagnostics = compile_rust(source, work)
    if exe is None:
        return None, "backend failure (generated Rust did not compile): " + diagnostics
    return [str(exe)], ""


def prepare_rust(task: dict, path: Path, work: Path):
    name = task["name"]
    if task["errors"]:
        outcome = lambda v: f"match {v} {{ Ok(x) => bench_ok(x), Err(e) => bench_err(e) }}"  # noqa: E731
    else:
        outcome = lambda v: f"bench_ok({v})"  # noqa: E731
    source = path.read_text() + "\n" + rust_main(task, lambda a: f"{name}({a})", outcome, str_as_ref=True)
    exe, diagnostics = compile_rust(source, work)
    if exe is None:
        return None, diagnostics
    return [str(exe)], ""


PY_HARNESS = r"""
import importlib.util, json, sys
spec = importlib.util.spec_from_file_location("candidate", sys.argv[1])
task = json.loads(open(sys.argv[2]).read())
index = int(sys.argv[3])
try:
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    fn = getattr(module, task["name"])
except Exception as e:
    print(json.dumps({"crash": f"load: {type(e).__name__}: {e}"})); sys.exit(0)
args = task["tests"][index]["args"]
try:
    value = fn(*args)
except ValueError as e:
    print(json.dumps({"err": str(e.args[0]) if e.args else ""})); sys.exit(0)
except BaseException as e:
    print(json.dumps({"crash": f"{type(e).__name__}: {e}"[:200]})); sys.exit(0)
try:
    print(json.dumps({"ok": value}))
except TypeError:
    print(json.dumps({"crash": f"unserializable return {type(value).__name__}"}))
"""


def prepare_python(task: dict, path: Path, work: Path):
    compiled = subprocess.run(
        [sys.executable, "-I", "-m", "py_compile", str(path)], capture_output=True, text=True
    )
    if compiled.returncode != 0:
        return None, compiled.stderr.strip()[-2000:]
    harness = work / "harness.py"
    harness.write_text(PY_HARNESS)
    task_file = work / "task.json"
    task_file.write_text(json.dumps(task))
    return [sys.executable, "-I", str(harness), str(path), str(task_file)], ""


LANGS = {
    "irq": (".irq", prepare_irq),
    "python": (".py", prepare_python),
    "rust": (".rs", prepare_rust),
}


# ---------------------------------------------------------------- judging
def type_ok(value, ty: str) -> bool:
    if ty.startswith("list<"):
        return isinstance(value, list) and all(type_ok(v, ty[5:-1]) for v in value)
    if ty == "bool":
        return isinstance(value, bool)
    if ty == "str":
        return isinstance(value, str)
    if ty in LIMITS:
        lo, hi = LIMITS[ty]
        return isinstance(value, int) and not isinstance(value, bool) and lo <= value <= hi
    return False


def judge(task: dict, test: dict, got: dict) -> bool:
    if "ok" in test:
        return "ok" in got and type_ok(got["ok"], task["returns"]) and got["ok"] == test["ok"]
    return got.get("err") == test["err"]


def evaluate(lang: str, solutions: Path, only: list[str] | None = None) -> dict:
    suffix, prepare = LANGS[lang]
    results = {}
    for task in load_tasks():
        if only and task["name"] not in only:
            continue
        path = solutions / f"{task['name']}{suffix}"
        entry = {"compiled": False, "passed": 0, "total": len(task["tests"]), "failures": []}
        if not path.exists():
            entry["diagnostics"] = "missing solution file"
            results[task["name"]] = entry
            continue
        work = Path(tempfile.mkdtemp(prefix=f"irqbench_{lang}_"))
        try:
            command, diagnostics = prepare(task, path.resolve(), work)
            if command is None:
                entry["diagnostics"] = diagnostics
            else:
                entry["compiled"] = True
                for index, test in enumerate(task["tests"]):
                    got = run_indexed(command, index)
                    if judge(task, test, got):
                        entry["passed"] += 1
                    else:
                        expected = {k: test[k] for k in ("ok", "err") if k in test}
                        entry["failures"].append({"args": test["args"], "expected": expected, "got": got})
        finally:
            shutil.rmtree(work, ignore_errors=True)
        results[task["name"]] = entry
    return results


def summarize(results: dict) -> dict:
    tasks = len(results)
    return {
        "tasks": tasks,
        "compiled": sum(r["compiled"] for r in results.values()),
        "fully_correct": sum(r["compiled"] and r["passed"] == r["total"] for r in results.values()),
        "tests_passed": sum(r["passed"] for r in results.values()),
        "tests_total": sum(r["total"] for r in results.values()),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--lang", choices=sorted(LANGS), required=True)
    parser.add_argument("--solutions", type=Path, required=True)
    parser.add_argument("--task", action="append", help="evaluate only this task (repeatable)")
    parser.add_argument("--json", type=Path, help="write full results here")
    args = parser.parse_args()
    results = evaluate(args.lang, args.solutions, args.task)
    summary = summarize(results)
    for name, r in results.items():
        status = "PASS" if r["compiled"] and r["passed"] == r["total"] else ("FAIL" if r["compiled"] else "NOCOMPILE")
        print(f"{status:9} {name:22} {r['passed']}/{r['total']}")
        if status == "NOCOMPILE":
            print("          " + r.get("diagnostics", "")[:300].replace("\n", " "))
        for f in r["failures"][:3]:
            print(f"          args={f['args']} expected={f['expected']} got={f['got']}")
    print(json.dumps(summary))
    if args.json:
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(json.dumps({"lang": args.lang, "summary": summary, "results": results}, indent=1))
    return 0 if summary["fully_correct"] == summary["tasks"] else 1


if __name__ == "__main__":
    sys.exit(main())
