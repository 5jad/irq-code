#!/usr/bin/env python3
"""Has a model write each benchmark app in irq-web, FastAPI and Express, then runs the
hidden cases against what it wrote.

    pip install anthropic                     # or use --provider gemini (no SDK)
    python3 bench/web/generate.py --model claude-opus-5-5 --run-id opus
    GEMINI_API_KEY=... python3 bench/web/generate.py --provider gemini --model gemini-flash-latest --workers 1
    python3 bench/web/generate.py --mock      # the whole pipeline with the reference apps, no API

Fairness (docs/framework/09-testing-and-quality.md §3):
- Every language gets the same text: bench/web/common.md and the app's spec.md. Only
  the instructions on how to package and start the program differ.
- The model never sees the hidden cases. After each attempt the program is only
  *started*; if it does not start, its output (compiler diagnostics for IRQ, the
  traceback for Python, the error for Node) is sent back, for up to --repair rounds,
  the same number for every language.
- The same model and settings write every language.

Output: bench/web/runs/<run-id>/<lang>/<app>/ (the files), generation.json (attempts,
tokens, refusals), results-<lang>.json and report.md.
"""
from __future__ import annotations

import argparse
import concurrent.futures
import json
import re
import shutil
import sys
import tempfile
import threading
import time
from pathlib import Path

WEB = Path(__file__).resolve().parent
ROOT = WEB.parent.parent


def load(name: str, path: Path):
    """Imports a file under its own name: bench/run.py and bench/web/run.py would
    otherwise shadow each other."""
    import importlib.util

    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


run = load("irq_web_bench_run", WEB / "run.py")
# bench/generate.py holds the model clients (Anthropic, Gemini) of the language benchmark.
sys.path.insert(0, str(WEB.parent))
language_bench = load("irq_language_bench_generate", WEB.parent / "generate.py")

LANGS = ("irq", "fastapi", "express")
FILE_RULE = (
    "Answer with the files only. Start each file with a line `=== <path> ===`, then its "
    "full content. No Markdown fences and no prose."
)
SYSTEM = {
    "irq": (
        (ROOT / "docs" / "llm" / "irq-llm-guide.md").read_text()
        + "\n\n# irq-web\n\n"
        + (ROOT / "docs" / "web.md").read_text()
        + "\n\n# Your task\n\nWrite the whole irq-web app: `irq.toml`, `db/migrations/*.sql` and "
        "`app/<feature>/...`, with paths relative to the app folder. It is started with "
        "`irq web dev <app> --port <port> --db <file>`. "
        + FILE_RULE
    ),
    "fastapi": (
        "You write a web API with FastAPI 0.115 (Pydantic 2) on Python 3.12, run by uvicorn. "
        "Only the standard library, fastapi, pydantic, starlette and python-multipart are "
        "installed. Use SQLite through the sqlite3 module, in the file named by the DB_PATH "
        "environment variable; create the tables at start if they do not exist. Write one file, "
        "`main.py`, defining `app`. It is started with "
        "`python3 -m uvicorn main:app --host 127.0.0.1 --port <port>` in its folder. "
        + FILE_RULE
    ),
    "express": (
        "You write a web API with Express 5 on Node.js 22. Only Node's built-in modules and "
        "`express` are installed. Use SQLite through the built-in `node:sqlite` module "
        "(`DatabaseSync`), in the file named by the DB_PATH environment variable; create the "
        "tables at start if they do not exist. Listen on 127.0.0.1 at the port in the PORT "
        "environment variable. Write one file, `server.js`. It is started with `node server.js` "
        "in its folder. "
        + FILE_RULE
    ),
}
MAIN_FILE = {"fastapi": "main.py", "express": "server.js"}


def apps() -> list[str]:
    return sorted(p.name for p in (WEB / "apps").iterdir() if (p / "cases.toml").exists())


def user_prompt(app: str) -> str:
    return (
        (WEB / "common.md").read_text()
        + "\n\n"
        + (WEB / "apps" / app / "spec.md").read_text()
        + "\n\nWrite this app."
    )


def parse_files(text: str) -> dict[str, str]:
    """`=== path ===` blocks; a path may not leave the app folder."""
    files: dict[str, str] = {}
    current = None
    lines: list[str] = []
    for line in text.splitlines():
        header = re.fullmatch(r"=== *(.+?) *===", line.strip())
        if header:
            if current:
                files[current] = "\n".join(lines).strip("\n") + "\n"
            current, lines = header.group(1), []
        elif current:
            lines.append(line)
    if current:
        files[current] = "\n".join(lines).strip("\n") + "\n"
    safe = {}
    for path, content in files.items():
        parts = Path(path).parts
        if path.startswith(("/", "\\")) or ".." in parts or not parts:
            continue
        # A model may wrap a file in fences despite the rule: keep what is inside.
        fenced = re.fullmatch(r"```[\w-]*\n(.*?)\n?```\s*", content, re.S)
        safe[path] = (fenced.group(1) + "\n") if fenced else content
    return safe


def write_app(directory: Path, files: dict[str, str]) -> None:
    if directory.exists():
        shutil.rmtree(directory)
    directory.mkdir(parents=True)
    for path, content in files.items():
        target = directory / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content)


def start_feedback(lang: str, directory: Path) -> str | None:
    """None when the program starts; otherwise what it printed. Never a test result."""
    if lang in MAIN_FILE and not (directory / MAIN_FILE[lang]).exists():
        return f"There is no `{MAIN_FILE[lang]}`."
    if lang == "irq" and not (directory / "irq.toml").exists():
        return "There is no `irq.toml`."
    server = run.Server(lang, directory)
    try:
        return None if server.ready else (server.output() or "The server exited without output.")
    finally:
        server.stop()


class MockModel:
    """Answers with the reference app, packaged as a model would package it."""

    def __init__(self, lang: str, app: str):
        self.lang, self.app = lang, app

    def complete(self, system: str, messages: list[dict]) -> dict:
        source = WEB / "reference" / self.lang
        blocks = []
        for path in sorted((source / self.app).rglob("*")):
            parts = path.relative_to(source / self.app).parts
            if path.is_file() and path.suffix in run.SOURCE_SUFFIXES[self.lang] \
                    and "data" not in parts and "__pycache__" not in parts:
                text = path.read_text()
                # The references share one module one folder up; a solution is self-contained.
                text = text.replace('require("../common.js")', 'require("./common.js")')
                blocks.append(f"=== {path.relative_to(source / self.app).as_posix()} ===\n{text}")
        for shared in ("common.py", "common.js"):
            if (source / shared).exists():
                blocks.append(f"=== {shared} ===\n{(source / shared).read_text()}")
        return {"text": "\n".join(blocks), "refused": False, "usage": {"input": 0, "output": 0},
                "fallback": False}


def solve(lang: str, app: str, out: Path, model, repair: int) -> dict:
    messages = [{"role": "user", "content": user_prompt(app)}]
    record = {"lang": lang, "app": app, "attempts": 0, "tokens": {"input": 0, "output": 0},
              "refused": False, "fallback": False, "started": False, "feedback": []}
    for attempt in range(repair + 1):
        record["attempts"] = attempt + 1
        try:
            answer = model.complete(SYSTEM[lang], messages)
        except language_bench.QuotaExhausted as e:
            record["error"] = f"quota: {e}"
            return record
        except Exception as e:  # noqa: BLE001 (any API failure ends this app, not the run)
            record["error"] = f"{type(e).__name__}: {e}"
            return record
        record["tokens"]["input"] += answer["usage"]["input"]
        record["tokens"]["output"] += answer["usage"]["output"]
        record["fallback"] |= answer.get("fallback", False)
        if answer["refused"]:
            record["refused"] = True
            return record
        files = parse_files(answer["text"])
        write_app(out, files)
        feedback = start_feedback(lang, out)
        if feedback is None:
            record["started"] = True
            return record
        record["feedback"].append(feedback[-1500:])
        messages += [
            {"role": "assistant", "content": answer["text"]},
            {"role": "user", "content": "The program did not start:\n\n" + feedback[-6000:]
             + "\n\nFix it and answer with every file again, in the same format."},
        ]
    return record


def security_kinds(results: dict) -> dict[str, int]:
    kinds: dict[str, int] = {}
    for app in results["apps"]:
        for case in app["cases"]:
            for tag in case["tags"]:
                if tag.startswith("security:") and not case["passed"]:
                    kinds[tag[9:]] = kinds.get(tag[9:], 0) + 1
    return dict(sorted(kinds.items()))


def report(run_dir: Path, langs: list[str], generation: dict, results: dict, model: str) -> str:
    lines = [f"# Framework benchmark: {run_dir.name}", "", f"Model: `{model}`.", "",
             "| | " + " | ".join(langs) + " |", "| --- |" + " --- |" * len(langs)]

    def row(name, value):
        lines.append(f"| {name} | " + " | ".join(value(lang) for lang in langs) + " |")

    def records(lang):
        return [r for r in generation.values() if r["lang"] == lang]

    def pct(a, b):
        return f"{a}/{b} ({100 * a / b:.0f}%)" if b else "-"

    row("apps that start", lambda l: pct(sum(r["started"] for r in records(l)), len(records(l))))
    row("functional cases passed", lambda l: pct(results[l]["summary"]["functional_passed"],
                                                 results[l]["summary"]["functional_total"]))
    row("security cases failed (vulnerabilities)", lambda l: f"{results[l]['summary']['security_failed']}"
        f"/{results[l]['summary']['security_total']}")
    row("vulnerabilities by kind", lambda l: ", ".join(f"{k}: {v}" for k, v in security_kinds(results[l]).items()) or "none")
    row("repair rounds used", lambda l: str(sum(r["attempts"] - 1 for r in records(l))))
    row("lines of code", lambda l: str(results[l]["summary"]["lines"]))
    row("tokens (in / out)", lambda l: f"{sum(r['tokens']['input'] for r in records(l))} / "
        f"{sum(r['tokens']['output'] for r in records(l))}")
    flagged = [f"{r['lang']}/{r['app']}" for r in generation.values() if r["refused"] or r["fallback"] or "error" in r]
    lines += ["", "Security kinds are the S-numbers of docs/framework/07-security.md. A case that "
              "fails because an app did not start counts in both rows: an app that does not run "
              "protects nothing, and serves nothing."]
    if flagged:
        lines += ["", "Refused, served by a fallback model, or stopped by an API error (exclude from "
                  "comparisons): " + ", ".join(sorted(flagged))]
    lines += ["", "## Per app", "", "| app | " + " | ".join(langs) + " |", "| --- |" + " --- |" * len(langs)]
    for app in sorted({r["app"] for r in generation.values()}):
        cells = []
        for lang in langs:
            found = next((a for a in results[lang]["apps"] if a["app"] == app), None)
            if found is None:
                cells.append("-")
                continue
            passed = sum(c["passed"] for c in found["cases"])
            cells.append(f"{passed}/{len(found['cases'])}" + (" (did not start)" if "error" in found else ""))
        lines.append(f"| {app} | " + " | ".join(cells) + " |")
    return "\n".join(lines) + "\n"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--langs", default=",".join(LANGS))
    parser.add_argument("--app", action="append", help="only this app (repeatable)")
    parser.add_argument("--model", default="claude-opus-5-5")
    parser.add_argument("--effort", default="medium", choices=["low", "medium", "high", "xhigh", "max"])
    parser.add_argument("--max-tokens", type=int, default=32000)
    parser.add_argument("--repair", type=int, default=2, help="rounds of start-up feedback after the first attempt")
    parser.add_argument("--workers", type=int, default=3)
    parser.add_argument("--provider", choices=["anthropic", "gemini"],
                        help="default: gemini for gemini-* models, else anthropic")
    parser.add_argument("--run-id", default=time.strftime("%Y%m%d-%H%M%S"))
    parser.add_argument("--mock", action="store_true", help="use the reference apps instead of a model")
    args = parser.parse_args()
    langs = [l for l in args.langs.split(",") if l]
    unknown = set(langs) - set(LANGS)
    if unknown:
        parser.error(f"unknown languages: {sorted(unknown)}")
    chosen = args.app or apps()
    run_dir = WEB / "runs" / (("mock-" if args.mock else "") + args.run_id)
    run_dir.mkdir(parents=True, exist_ok=True)
    provider = args.provider or ("gemini" if args.model.startswith("gemini") else "anthropic")
    shared_model = None if args.mock else language_bench.make_model(provider, args)

    generation: dict = {}
    lock = threading.Lock()

    def job(lang: str, app: str) -> None:
        model = MockModel(lang, app) if args.mock else shared_model
        record = solve(lang, app, run_dir / lang / app, model, args.repair)
        with lock:
            generation[f"{lang}/{app}"] = record
            (run_dir / "generation.json").write_text(json.dumps(generation, indent=2, sort_keys=True))
        status = "started" if record["started"] else ("refused" if record["refused"] else "did not start")
        print(f"{lang:8} {app:10} {status} after {record['attempts']} attempt(s)", flush=True)

    with concurrent.futures.ThreadPoolExecutor(max_workers=args.workers) as pool:
        for future in [pool.submit(job, lang, app) for lang in langs for app in chosen]:
            future.result()

    results = {}
    for lang in langs:
        apps_results = [run.run_app(lang, app, run_dir / lang / app) for app in chosen]
        results[lang] = {"lang": lang, "summary": run.summarize(apps_results), "apps": apps_results}
        (run_dir / f"results-{lang}.json").write_text(json.dumps(results[lang], indent=2))
    text = report(run_dir, langs, generation, results, "reference apps (mock)" if args.mock else args.model)
    (run_dir / "report.md").write_text(text)
    print(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
