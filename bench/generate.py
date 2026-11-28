#!/usr/bin/env python3
"""Generates benchmark solutions with a model, then evaluates them with run.py.

    pip install anthropic
    python3 bench/generate.py --langs irq,python,rust --run-id opus-medium
    GEMINI_API_KEY=... python3 bench/generate.py --model gemini-flash-latest --workers 1
    python3 bench/generate.py --mock    # pipeline self-test with reference solutions, no API calls

For every task and language the model gets the same task text and a language guide.
After each attempt the candidate is only *compiled* (irq check / rustc / py_compile);
compiler diagnostics, never test results, are fed back for up to --repair rounds.
That loop is exactly what IRQ claims to improve, so it is measured, not assumed.

Output: bench/runs/<run-id>/<lang>/<task>.<ext>, generation.json (attempts, tokens,
fallbacks) and results.json / report.md (evaluation).
"""
from __future__ import annotations

import argparse
import concurrent.futures
import json
import re
import subprocess
import sys
import tempfile
import threading
import time
import zlib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import run as bench  # noqa: E402

BENCH = Path(__file__).resolve().parent
EXT = {"irq": ".irq", "python": ".py", "rust": ".rs"}
TYPE_NOTE = (
    "Integer types: i32/i64 are signed 32/64-bit, u32/u64 are unsigned 32/64-bit; "
    "every input and result must stay within its type's range. list<T> is a list of T; "
    "str is a Unicode string."
)

SYSTEM = {
    "irq": (BENCH.parent / "docs" / "llm" / "irq-llm-guide.md").read_text(),
    "python": (
        "You write Python 3 code. Output ONLY the complete module source, no Markdown fences, no prose. "
        "Use only the standard library. Signal a failure by raising ValueError with the exact error name as its "
        'only argument, e.g. raise ValueError("Overflow"). Python integers are unbounded, so you must enforce '
        "the stated integer type ranges yourself."
    ),
    "rust": (
        "You write Rust (edition 2021, std only). Output ONLY the source, no Markdown fences, no prose, no main. "
        "Define the requested function as `pub fn`. A function that can fail returns "
        "Result<T, &'static str> with Err(\"ExactErrorName\"). Text results are String. "
        "Code is built with overflow checks on: an overflowing operation panics, which counts as a failure."
    ),
}


def signature(task: dict, lang: str) -> str:
    params = task["params"]
    ret, errors, name = task["returns"], task["errors"], task["name"]
    if lang == "irq":
        p = ", ".join(f"{n}: {t}" for n, t in params)
        tail = f" | err({', '.join(errors)})" if errors else ""
        return f"pub fn {name}({p}) -> {ret}{tail}"
    if lang == "python":
        def py(t):
            if t.startswith("list<"):
                return f"list[{py(t[5:-1])}]"
            return {"str": "str", "bool": "bool"}.get(t, "int")
        p = ", ".join(f"{n}: {py(t)}" for n, t in params)
        return f"def {name}({p}) -> {py(ret)}"
    rust_ret = bench.rust_type(ret)
    p = ", ".join(f"{n}: {bench.rust_type(t, param=True)}" for n, t in params)
    rt = f"Result<{rust_ret}, &'static str>" if errors else rust_ret
    return f"pub fn {name}({p}) -> {rt}"


def user_prompt(task: dict, lang: str) -> str:
    params = ", ".join(f"{n} ({t})" for n, t in task["params"])
    errors = (
        f"Possible errors (use these exact names): {', '.join(task['errors'])}."
        if task["errors"]
        else "This function cannot fail."
    )
    return (
        f"Task: {task['description']}\n"
        f"Inputs: {params}. Result type: {task['returns']}.\n{errors}\n{TYPE_NOTE}\n"
        f"Write exactly this function (you may add private helpers):\n{signature(task, lang)}\n"
        + (f"Start the file with `mod {task['name']}`.\n" if lang == "irq" else "")
    )


def strip_fences(text: str) -> str:
    match = re.search(r"```[a-zA-Z0-9_+-]*\n(.*?)```", text, re.S)
    return (match.group(1) if match else text).strip() + "\n"


def compile_feedback(lang: str, path: Path) -> str | None:
    """Returns compiler diagnostics, or None when the candidate compiles."""
    if lang == "irq":
        proc = subprocess.run([str(bench.irq_binary()), "check", str(path)], capture_output=True, text=True)
        return None if proc.returncode == 0 else proc.stdout.strip()
    if lang == "python":
        proc = subprocess.run([sys.executable, "-I", "-m", "py_compile", str(path)], capture_output=True, text=True)
        return None if proc.returncode == 0 else proc.stderr.strip()[-3000:]
    with tempfile.TemporaryDirectory() as work:
        proc = subprocess.run(
            ["rustc", "--edition", "2021", "--crate-type", "lib", "-A", "warnings",
             str(path), "-o", str(Path(work) / "lib.rlib")],
            capture_output=True, text=True,
        )
    return None if proc.returncode == 0 else proc.stderr.strip()[-3000:]


class Model:
    def __init__(self, model: str, effort: str, max_tokens: int):
        import anthropic  # imported lazily so --mock needs no SDK

        self.anthropic = anthropic
        self.client = anthropic.Anthropic()
        self.model, self.effort, self.max_tokens = model, effort, max_tokens

    def complete(self, system: str, messages: list[dict]) -> dict:
        response = self.client.beta.messages.create(
            model=self.model,
            max_tokens=self.max_tokens,
            system=system,
            messages=messages,
            output_config={"effort": self.effort},
            # If the model declines, the API re-runs the request on a fallback model.
            # Such samples are flagged in generation.json so they can be excluded.
            betas=["server-side-fallback-2026-07-01"],
            fallbacks="default",
        )
        if response.stop_reason == "refusal":
            return {"text": "", "refused": True, "usage": usage_of(response), "fallback": True}
        text = "".join(block.text for block in response.content if block.type == "text")
        fallback = any(e.type == "fallback_message" for e in (response.usage.iterations or []))
        return {"text": text, "refused": False, "usage": usage_of(response), "fallback": fallback,
                "truncated": response.stop_reason == "max_tokens"}


class QuotaExhausted(RuntimeError):
    """The API's daily quota is used up; retrying today is pointless."""


QUOTA_GONE = threading.Event()


class GeminiModel:
    """Google Gemini over its REST API (standard library only, no SDK).

    The key comes from GEMINI_API_KEY; without it no key header is sent, so a proxy
    that injects `x-goog-api-key` also works. Free-tier rate limits (HTTP 429) are
    retried with backoff; use --workers 1 on the free tier.
    """

    BASE = "https://generativelanguage.googleapis.com/v1beta"

    def __init__(self, model: str, max_tokens: int):
        import os

        self.model, self.max_tokens = model, max_tokens
        self.key = os.environ.get("GEMINI_API_KEY", "")
        self.base = os.environ.get("GEMINI_API_BASE", self.BASE).rstrip("/")

    def request(self, body: dict) -> dict:
        """POSTs with streaming (server-sent events), so a model that thinks for a
        long time keeps the connection alive, and merges the chunks into one
        generateContent-shaped response."""
        import http.client
        import urllib.error
        import urllib.request

        url = f"{self.base}/models/{self.model}:streamGenerateContent?alt=sse"
        headers = {"Content-Type": "application/json", "Accept": "text/event-stream"}
        if self.key:
            headers["x-goog-api-key"] = self.key
        delay = float(__import__("os").environ.get("GEMINI_RETRY_DELAY", "5"))
        last_error = "unknown"
        for attempt in range(8):
            req = urllib.request.Request(url, data=json.dumps(body).encode(), headers=headers, method="POST")
            try:
                with urllib.request.urlopen(req, timeout=300) as resp:
                    return merge_chunks(
                        json.loads(line[5:]) for line in (raw.decode().strip() for raw in resp)
                        if line.startswith("data:")
                    )
            except urllib.error.HTTPError as e:
                detail = e.read().decode(errors="replace")[:500]
                last_error = f"HTTP {e.code}: {detail}"
                if e.code == 429 and "per day" in detail.lower().replace("perday", "per day"):
                    raise QuotaExhausted(last_error) from None
                if e.code not in (429, 500, 502, 503, 504):
                    break
            except (urllib.error.URLError, http.client.HTTPException, OSError, ValueError) as e:
                last_error = f"{type(e).__name__}: {e}"
            if attempt < 7:
                time.sleep(delay)
                delay = min(delay * 2, 120)
        raise RuntimeError(f"Gemini API: {last_error}")

    def complete(self, system: str, messages: list[dict]) -> dict:
        body = {
            "systemInstruction": {"parts": [{"text": system}]},
            "contents": [
                {"role": "model" if m["role"] == "assistant" else "user", "parts": [{"text": m["content"]}]}
                for m in messages
            ],
            "generationConfig": {"maxOutputTokens": self.max_tokens},
        }
        data = self.request(body)
        meta = data.get("usageMetadata", {})
        usage = {"input": meta.get("promptTokenCount", 0),
                 "output": meta.get("candidatesTokenCount", 0) + meta.get("thoughtsTokenCount", 0)}
        candidates = data.get("candidates") or []
        if not candidates:
            # Blocked prompt (promptFeedback.blockReason): counted as a refusal.
            return {"text": "", "refused": True, "usage": usage, "fallback": False}
        candidate = candidates[0]
        parts = (candidate.get("content") or {}).get("parts") or []
        text = "".join(p.get("text", "") for p in parts if not p.get("thought"))
        finish = candidate.get("finishReason", "")
        refused = finish in ("SAFETY", "RECITATION", "PROHIBITED_CONTENT", "BLOCKLIST", "SPII")
        return {"text": text, "refused": refused, "usage": usage, "fallback": False,
                "truncated": finish == "MAX_TOKENS"}


def merge_chunks(chunks) -> dict:
    """Joins streamed Gemini chunks: parts are concatenated, the last finish reason
    and usage metadata win."""
    parts: list[dict] = []
    finish, usage, blocked = "", {}, None
    for chunk in chunks:
        usage = chunk.get("usageMetadata", usage)
        blocked = chunk.get("promptFeedback", {}).get("blockReason", blocked)
        for candidate in chunk.get("candidates") or []:
            parts += (candidate.get("content") or {}).get("parts") or []
            finish = candidate.get("finishReason", finish)
    if not parts and (blocked or not finish):
        return {"usageMetadata": usage}
    return {"candidates": [{"content": {"parts": parts}, "finishReason": finish}], "usageMetadata": usage}


def make_model(provider: str, args):
    if provider == "gemini":
        return GeminiModel(args.model, args.max_tokens)
    return Model(args.model, args.effort, args.max_tokens)


def usage_of(response) -> dict:
    return {"input": response.usage.input_tokens, "output": response.usage.output_tokens}


class MockModel:
    """Returns the reference solution; checks the pipeline without API calls."""

    def __init__(self, lang_of_task):
        self.lang_of_task = lang_of_task

    def complete(self, system: str, messages: list[dict]) -> dict:
        lang, name = self.lang_of_task
        text = (BENCH / "reference" / lang / f"{name}{EXT[lang]}").read_text()
        return {"text": f"```\n{text}```", "refused": False, "usage": {"input": 0, "output": 0}, "fallback": False}


def few_shot_examples(task: dict, lang: str, count: int) -> str:
    """Reference IRQ solutions of *other* tasks, appended to the IRQ system prompt."""
    if lang != "irq" or count <= 0:
        return ""
    others = [t["name"] for t in bench.load_tasks() if t["name"] != task["name"]]
    chosen = sorted(others, key=lambda name: zlib.crc32(f"{task['name']}/{name}".encode()))[:count]
    blocks = [(BENCH / "reference" / "irq" / f"{name}.irq").read_text() for name in sorted(chosen)]
    return "\n\n## Worked examples (other tasks)\n" + "".join(f"```\n{b}```\n" for b in blocks)


def autofix(path: Path) -> bool:
    """Applies `irq fix` in place; returns True if the file now checks."""
    proc = subprocess.run([str(bench.irq_binary()), "fix", str(path)], capture_output=True, text=True)
    if proc.stdout:
        path.write_text(proc.stdout)
    return proc.returncode == 0


def solve(task: dict, lang: str, out_dir: Path, model, repair: int, few_shot: int = 0,
          use_autofix: bool = False) -> dict | None:
    system = SYSTEM[lang] + few_shot_examples(task, lang, few_shot)
    messages = [{"role": "user", "content": user_prompt(task, lang)}]
    path = out_dir / f"{task['name']}{EXT[lang]}"
    record = {"attempts": 0, "input_tokens": 0, "output_tokens": 0, "fallback": False,
              "refused": False, "compiled": False, "diagnostics": []}
    for attempt in range(repair + 1):
        if isinstance(model, MockModel):
            model.lang_of_task = (lang, task["name"])
        try:
            reply = model.complete(system, messages)
        except QuotaExhausted:
            # Daily quota gone: drop the whole task so a later --resume redoes it
            # from scratch (a half-repaired sample would not be comparable).
            QUOTA_GONE.set()
            path.unlink(missing_ok=True)
            return None
        except RuntimeError as e:
            # API failure (e.g. daily quota): keep the run going and record it.
            record["api_error"] = str(e)[:500]
            break
        record["attempts"] = attempt + 1
        record["input_tokens"] += reply["usage"]["input"]
        record["output_tokens"] += reply["usage"]["output"]
        record["fallback"] |= reply["fallback"]
        if reply["refused"]:
            record["refused"] = True
            break
        path.write_text(strip_fences(reply["text"]))
        feedback = compile_feedback(lang, path)
        if feedback is not None and use_autofix and lang == "irq" and autofix(path):
            record["autofixed"] = record.get("autofixed", 0) + 1
            feedback = None
        if feedback is None:
            record["compiled"] = True
            break
        record["diagnostics"].append(feedback[:2000])
        messages += [
            {"role": "assistant", "content": reply["text"]},
            {"role": "user", "content": "The compiler rejected this code:\n" + feedback
             + "\nReturn the complete corrected file only."},
        ]
    return record


def expected_tasks(run_dir: Path) -> list[str]:
    meta = json.loads((run_dir / "generation.json").read_text()).get("meta", {}) if (run_dir / "generation.json").exists() else {}
    return meta.get("tasks") or [t["name"] for t in bench.load_tasks()]


def report(run_dir: Path, langs: list[str], generation: dict, evaluation: dict) -> str:
    lines = ["# IRQ benchmark run", "", f"Run: `{run_dir.name}`", "",
             "| language | compiled | fully correct | tests passed | first-try compile | mean attempts | output tokens |",
             "| --- | --- | --- | --- | --- | --- | --- |"]
    for lang in langs:
        s = bench.summarize(evaluation[lang])
        g = [r for r in generation[lang].values() if r.get("attempts")]
        first = sum(r["compiled"] and r["attempts"] == 1 for r in g)
        attempts = sum(r["attempts"] for r in g) / max(len(g), 1)
        tokens = sum(r["output_tokens"] for r in g)
        lines.append(
            f"| {lang} | {s['compiled']}/{s['tasks']} | {s['fully_correct']}/{s['tasks']} | "
            f"{s['tests_passed']}/{s['tests_total']} | {first}/{s['tasks']} | {attempts:.2f} | {tokens} |"
        )
    flagged = [f"{lang}/{name}" for lang in langs for name, r in generation[lang].items() if r["fallback"] or r["refused"]]
    api_errors = [f"{lang}/{name}" for lang in langs for name, r in generation[lang].items() if r.get("api_error")]
    if api_errors:
        lines += ["", "API errors, no answer (exclude when comparing): " + ", ".join(api_errors)]
    if flagged:
        lines += ["", "Samples served by a fallback model or refused (exclude when comparing): " + ", ".join(flagged)]
    recovered = [f"{lang}/{name}" for lang in langs for name, r in generation[lang].items() if r.get("recovered")]
    if recovered:
        lines += ["", "Recovered from an interrupted run without attempt records (counted in the scores, "
                  "not in first-try / attempts / tokens): " + ", ".join(recovered)]
    pending = [f"{lang}/{name}" for lang in langs for name in expected_tasks(run_dir) if name not in generation[lang]]
    if pending:
        lines += ["", f"**Incomplete run:** {len(pending)} samples not generated yet (resume with --resume): "
                  + ", ".join(pending)]
    lines += ["", "Failures per language are listed in `results.json`."]
    return "\n".join(lines) + "\n"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--langs", default="irq,python,rust")
    parser.add_argument("--model", default="claude-opus-5-5")
    parser.add_argument("--effort", default="medium", choices=["low", "medium", "high", "xhigh", "max"])
    parser.add_argument("--max-tokens", type=int, default=16000)
    parser.add_argument("--repair", type=int, default=2, help="compiler-feedback rounds after the first attempt")
    parser.add_argument("--few-shot", type=int, default=0, help="IRQ only: N reference solutions of other tasks in the prompt")
    parser.add_argument("--autofix", action="store_true", help="IRQ only: apply `irq fix` before asking the model to repair")
    parser.add_argument("--workers", type=int, default=4)
    parser.add_argument("--task", action="append", help="only this task (repeatable)")
    parser.add_argument("--run-id", default=time.strftime("%Y%m%d-%H%M%S"))
    parser.add_argument("--mock", action="store_true", help="use reference solutions instead of the API")
    parser.add_argument("--resume", action="store_true",
                        help="continue an interrupted run: keep finished samples, generate only the missing ones")
    parser.add_argument("--provider", choices=["anthropic", "gemini"],
                        help="API to call (default: gemini for gemini-* models, else anthropic)")
    args = parser.parse_args()
    provider = args.provider or ("gemini" if args.model.startswith("gemini") else "anthropic")

    langs = [lang.strip() for lang in args.langs.split(",") if lang.strip()]
    tasks = [t for t in bench.load_tasks() if not args.task or t["name"] in args.task]
    run_dir = BENCH / "runs" / (("mock-" if args.mock else "") + args.run_id)
    meta = {"model": "mock" if args.mock else args.model, "provider": "mock" if args.mock else provider,
            "effort": args.effort if provider == "anthropic" else None, "repair": args.repair,
            "few_shot": args.few_shot, "autofix": args.autofix, "tasks": [t["name"] for t in tasks]}
    generation: dict = {lang: {} for lang in langs}
    gen_file = run_dir / "generation.json"
    if args.resume and gen_file.exists():
        previous = json.loads(gen_file.read_text())
        old = {k: v for k, v in previous["meta"].items() if k != "tasks"}
        new = {k: v for k, v in meta.items() if k != "tasks"}
        if old != new:
            sys.exit(f"--resume: settings differ from the interrupted run: {old} != {new}")
        for lang in langs:
            generation[lang].update(previous["generation"].get(lang, {}))
    elif args.resume and run_dir.exists():
        print("--resume: no generation.json; keeping existing solution files as recovered samples")
    elif run_dir.exists() and not args.mock:
        sys.exit(f"{run_dir} exists; pass --resume to continue it or choose another --run-id")

    def save():
        gen_file.write_text(json.dumps({"meta": meta, "generation": generation}, indent=1))

    evaluation: dict = {}
    for lang in langs:
        out_dir = run_dir / lang
        out_dir.mkdir(parents=True, exist_ok=True)
        todo = []
        for task in tasks:
            record = generation[lang].get(task["name"])
            if record is not None and not record.get("api_error"):
                continue
            if record is None and args.resume and (out_dir / f"{task['name']}{EXT[lang]}").exists():
                generation[lang][task["name"]] = {"recovered": True, "attempts": None, "compiled": True,
                                                  "output_tokens": 0, "fallback": False, "refused": False}
                continue
            todo.append(task)

        def job(task, lang=lang, out_dir=out_dir):
            if QUOTA_GONE.is_set():
                return task["name"], None
            model = MockModel((lang, task["name"])) if args.mock else make_model(provider, args)
            return task["name"], solve(task, lang, out_dir, model, args.repair, args.few_shot, args.autofix)

        with concurrent.futures.ThreadPoolExecutor(max_workers=args.workers) as pool:
            for name, record in pool.map(job, todo):
                if record is not None:
                    generation[lang][name] = record
                else:
                    generation[lang].pop(name, None)
        save()
        evaluation[lang] = bench.evaluate(lang, out_dir, [t["name"] for t in tasks])
        print(lang, json.dumps(bench.summarize(evaluation[lang])))

    save()
    (run_dir / "results.json").write_text(json.dumps(evaluation, indent=1))
    (run_dir / "report.md").write_text(report(run_dir, langs, generation, evaluation))
    if QUOTA_GONE.is_set():
        print("Daily API quota exhausted: the run is incomplete; run again with --resume after the quota resets.")
    print((run_dir / "report.md").read_text())
    return 0


if __name__ == "__main__":
    sys.exit(main())
