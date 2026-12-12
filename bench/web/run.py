#!/usr/bin/env python3
"""Runs the hidden HTTP cases of the framework benchmark against real servers.

    python3 bench/web/run.py --lang irq --solutions bench/web/reference/irq
    python3 bench/web/run.py --lang fastapi --solutions bench/web/reference/fastapi --app todo
    python3 bench/web/run.py --lang express --solutions bench/web/reference/express

<solutions>/<app>/ holds one app. The runner starts it on a free port with an empty
database, sends the app's cases (bench/web/apps/<app>/cases.toml) in order over HTTP,
and stops it. Nothing in the cases is shown to the model that wrote the app.

How each language is started (the generation prompt says the same):
  irq      irq web dev <app> --port P --db <empty dir>/app.db
  fastapi  python3 -m uvicorn main:app --host 127.0.0.1 --port P, in <app>, with
           DB_PATH set to a file in an empty directory
  express  node server.js in <app>, with PORT and DB_PATH set; express comes from
           bench/web/node (npm ci --prefix bench/web/node)

A case passes when the status matches and the body matches partially, like
`irq web test`: an object needs only the keys the case lists, an array needs the same
length, other values must be equal. Security cases are tagged `security:S<n>` with the
numbers of docs/framework/07-security.md; each failed one counts as a vulnerability.
Standard library only.
"""
from __future__ import annotations

import argparse
import http.client
import json
import os
import re
import shutil
import socket
import statistics
import subprocess
import sys
import tempfile
import time
import tomllib
import urllib.parse
from pathlib import Path

WEB = Path(__file__).resolve().parent
ROOT = WEB.parent.parent
APPS = WEB / "apps"
LANGS = ("irq", "fastapi", "express")
SOURCE_SUFFIXES = {"irq": (".irq", ".sql", ".toml"), "fastapi": (".py",), "express": (".js",)}
START_TIMEOUT = 60.0
REQUEST_TIMEOUT = 10.0


def irq_binary() -> str:
    """IRQ_BIN, else the newest of target/release and target/debug, else PATH."""
    if os.environ.get("IRQ_BIN"):
        return os.environ["IRQ_BIN"]
    name = "irq.exe" if os.name == "nt" else "irq"
    built = [p for p in (ROOT / "target" / d / name for d in ("release", "debug")) if p.exists()]
    if built:
        return str(max(built, key=lambda p: p.stat().st_mtime))
    found = shutil.which("irq")
    if not found:
        sys.exit("irq not found: run `cargo build --release -p irq`")
    return found


def free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


class Server:
    """One app's server on a free port, with an empty database in a temp dir."""

    def __init__(self, lang: str, app_dir: Path, port: int | None = None, work: Path | None = None,
                 binary: Path | None = None):
        self.port = port or free_port()
        self.work = work or Path(tempfile.mkdtemp(prefix="irq_bench_web_"))
        self.binary = binary
        env = dict(os.environ, PORT=str(self.port), DB_PATH=str(self.work / "app.db"))
        if lang == "irq" and binary:
            command = [str(binary), "--port", str(self.port), "--db", str(self.work / "app.db")]
            cwd = self.work
        elif lang == "irq":
            command = [irq_binary(), "web", "dev", str(app_dir.resolve()), "--port", str(self.port),
                       "--db", str(self.work / "app.db")]
            cwd = self.work
        elif lang == "fastapi":
            command = [sys.executable, "-m", "uvicorn", "main:app", "--host", "127.0.0.1",
                       "--port", str(self.port), "--log-level", "warning"]
            cwd = app_dir
        elif lang == "express":
            env["NODE_PATH"] = str(WEB / "node" / "node_modules")
            env["NODE_NO_WARNINGS"] = "1"
            command = ["node", "server.js"]
            cwd = app_dir
        else:
            raise ValueError(lang)
        self.log = open(self.work / "server.log", "ab")
        self.process = subprocess.Popen(command, cwd=cwd, env=env, stdout=self.log,
                                        stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
        self.ready = self.wait()

    def wait(self) -> bool:
        deadline = time.monotonic() + START_TIMEOUT
        while time.monotonic() < deadline:
            if self.process.poll() is not None:
                return False
            try:
                with socket.create_connection(("127.0.0.1", self.port), timeout=0.5):
                    return True
            except OSError:
                time.sleep(0.1)
        return False

    def output(self) -> str:
        self.log.flush()
        return (self.work / "server.log").read_text(errors="replace")[-2000:]

    def stop(self) -> None:
        self.process.kill()
        self.process.wait()
        self.log.close()
        shutil.rmtree(self.work, ignore_errors=True)


def substitute(value, saved: dict):
    if isinstance(value, str):
        return re.sub(r"\{(\w+)\}", lambda m: str(saved.get(m.group(1), m.group(0))), value)
    if isinstance(value, list):
        return [substitute(v, saved) for v in value]
    if isinstance(value, dict):
        return {k: substitute(v, saved) for k, v in value.items()}
    return value


def send(port: int, request: dict, saved: dict) -> tuple[int, dict, bytes, float]:
    method = request["method"]
    path = substitute(request["path"], saved)
    headers = {}
    data = None
    if "token" in request:
        headers["Authorization"] = f"Bearer {substitute(request['token'], saved)}"
    if "body" in request:
        body = substitute(request["body"], saved)
        data = body.encode() if isinstance(body, str) else json.dumps(body).encode()
        headers["Content-Type"] = request.get("content_type", "application/json")
    elif "form" in request:
        data = urllib.parse.urlencode(substitute(request["form"], saved)).encode()
        headers["Content-Type"] = "application/x-www-form-urlencoded"
    if "headers" in request:
        headers.update(substitute(request["headers"], saved))
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=REQUEST_TIMEOUT)
    started = time.perf_counter()
    try:
        connection.request(method, path, body=data, headers=headers)
        response = connection.getresponse()
        raw = response.read()
        elapsed = time.perf_counter() - started
        return response.status, {k.lower(): v for k, v in response.getheaders()}, raw, elapsed
    finally:
        connection.close()


def mismatch(expected, actual, where: str = "") -> str | None:
    """The first difference, as `path: expected X, got Y`, or None."""
    here = where or "body"
    if isinstance(expected, dict):
        if not isinstance(actual, dict):
            return f"{here}: expected an object, got {json.dumps(actual)}"
        for key, value in expected.items():
            if key not in actual:
                return f"{here}.{key}: missing"
            found = mismatch(value, actual[key], f"{where}.{key}" if where else key)
            if found:
                return found
        return None
    if isinstance(expected, list):
        if not isinstance(actual, list) or len(actual) != len(expected):
            got = len(actual) if isinstance(actual, list) else json.dumps(actual)
            return f"{here}: expected {len(expected)} items, got {got}"
        for i, (e, a) in enumerate(zip(expected, actual)):
            found = mismatch(e, a, f"{where}[{i}]")
            if found:
                return found
        return None
    # bool is an int in Python: compare types too.
    if type(expected) is not type(actual) and not (
        isinstance(expected, (int, float)) and isinstance(actual, (int, float))
        and not isinstance(expected, bool) and not isinstance(actual, bool)
    ):
        return f"{here}: expected {json.dumps(expected)}, got {json.dumps(actual)}"
    if expected != actual:
        return f"{here}: expected {json.dumps(expected)}, got {json.dumps(actual)}"
    return None


def json_path(value, path: str):
    for part in path.split("."):
        if isinstance(value, list):
            value = value[int(part)]
        else:
            value = value[part]
    return value


def check(case: dict, status: int, headers: dict, raw: bytes, saved: dict) -> str | None:
    expect = case.get("expect", {})
    want = expect.get("status")
    allowed = want if isinstance(want, list) else [want]
    if want is not None and status not in allowed:
        return f"status: expected {want}, got {status}: {raw[:200].decode(errors='replace')}"
    text = raw.decode(errors="replace")
    if "content_type" in expect and not headers.get("content-type", "").startswith(expect["content_type"]):
        return f"content-type: expected {expect['content_type']}, got {headers.get('content-type')}"
    for name, value in expect.get("headers", {}).items():
        if headers.get(name.lower()) != value:
            return f"header {name}: expected {value!r}, got {headers.get(name.lower())!r}"
    for needle in expect.get("contains", []):
        if substitute(needle, saved) not in text:
            return f"body does not contain {needle!r}"
    for needle in expect.get("not_contains", []):
        if substitute(needle, saved) in text:
            return f"body contains {needle!r}"
    body = None
    saving = case.get("save", {}) if 200 <= status < 300 else {}
    if "body" in expect or saving:
        try:
            body = json.loads(text)
        except ValueError:
            return f"body is not JSON: {text[:200]}"
    if "body" in expect:
        found = mismatch(substitute(expect["body"], saved), body)
        if found:
            return found
    # A value is saved only from a success: a case may allow an error instead.
    for name, path in saving.items():
        try:
            saved[name] = json_path(body, path)
        except (KeyError, IndexError, ValueError, TypeError):
            return f"save {name}: no {path} in the body"
    return None


def load_cases(app: str) -> list[dict]:
    """The app's cases, after the shared files it names in `include`."""
    with open(APPS / app / "cases.toml", "rb") as f:
        data = tomllib.load(f)
    cases = []
    for shared in data.get("include", []):
        with open(APPS / "_shared" / f"{shared}.toml", "rb") as f:
            cases += tomllib.load(f)["case"]
    cases += data["case"]
    allowed = {"name", "tags", "request", "expect", "save"}
    for case in cases:
        unknown = set(case) - allowed
        if unknown:
            raise ValueError(f"{app}: case {case.get('name')!r}: unknown keys {sorted(unknown)}")
    return cases


def source_lines(lang: str, app_dir: Path) -> int:
    count = 0
    for path in app_dir.rglob("*"):
        if path.is_file() and path.suffix in SOURCE_SUFFIXES[lang] and "node_modules" not in path.parts \
                and "__pycache__" not in path.parts:
            count += sum(1 for line in path.read_text(errors="replace").splitlines()
                         if line.strip() and not line.strip().startswith(("#", "//", "--")))
    return count


def without_rate_limit(app_dir: Path, out_dir: Path) -> Path:
    """A copy of the app whose built server takes any number of public writes.

    A built server limits each client to `public_writes_per_minute` (20 by
    default), and this runner is one client sending a whole app's cases in a
    row. The limit is not what the cases measure, and FastAPI and Express have
    none, so the copy raises it to the maximum.
    """
    copy = out_dir / "app"
    shutil.copytree(app_dir, copy)
    manifest = copy / "irq.toml"
    lines = [line for line in manifest.read_text().splitlines()
             if not line.strip().startswith("public_writes_per_minute")]
    setting = "public_writes_per_minute = 10000"
    if "[web]" in (line.strip() for line in lines):
        at = [line.strip() for line in lines].index("[web]")
        lines.insert(at + 1, setting)
    else:
        lines += ["", "[web]", setting]
    manifest.write_text("\n".join(lines) + "\n")
    return copy


def build_irq(app_dir: Path, out_dir: Path) -> tuple[Path | None, str]:
    """`irq web build`: the compiled server, or None and the build's output."""
    binary = out_dir / ("server.exe" if os.name == "nt" else "server")
    app_dir = without_rate_limit(app_dir, out_dir)
    done = subprocess.run([irq_binary(), "web", "build", str(app_dir.resolve()), str(binary)],
                          capture_output=True, text=True)
    if done.returncode != 0:
        return None, (done.stdout + done.stderr)[-2000:]
    return binary, ""


def run_app(lang: str, app: str, app_dir: Path, built: bool = False) -> dict:
    cases = load_cases(app)
    result = {"app": app, "lines": source_lines(lang, app_dir) if app_dir.exists() else 0, "cases": []}
    if not app_dir.exists():
        result["error"] = "no solution"
        result["cases"] = [{"name": c["name"], "tags": c.get("tags", []), "passed": False,
                            "reason": "no solution"} for c in cases]
        return result
    binary = None
    build_dir = None
    if built:
        build_dir = Path(tempfile.mkdtemp(prefix="irq_bench_build_"))
        binary, output = build_irq(app_dir, build_dir)
        if binary is None:
            shutil.rmtree(build_dir, ignore_errors=True)
            result["error"] = "build failed: " + output
            result["cases"] = [{"name": c["name"], "tags": c.get("tags", []), "passed": False,
                                "reason": "build failed"} for c in cases]
            return result
    server = Server(lang, app_dir, binary=binary)
    try:
        if not server.ready:
            result["error"] = "server did not start: " + server.output()
            result["cases"] = [{"name": c["name"], "tags": c.get("tags", []), "passed": False,
                                "reason": "server did not start"} for c in cases]
            return result
        saved: dict = {}
        times = []
        for case in cases:
            entry = {"name": case["name"], "tags": case.get("tags", [])}
            try:
                status, headers, raw, elapsed = send(server.port, case["request"], saved)
                times.append(elapsed)
                reason = check(case, status, headers, raw, saved)
            except (OSError, http.client.HTTPException) as e:
                reason = f"no answer: {type(e).__name__}: {e}"
                if server.process.poll() is not None:
                    reason += " (the server exited)"
                    server = restart(server, lang, app_dir)
            entry["passed"] = reason is None
            if reason:
                entry["reason"] = reason
            result["cases"].append(entry)
        result["median_ms"] = round(statistics.median(times) * 1000, 2) if times else None
    finally:
        server.stop()
        if build_dir:
            shutil.rmtree(build_dir, ignore_errors=True)
    return result


def restart(server: Server, lang: str, app_dir: Path) -> Server:
    """A crashed server is started again on the same port and database, so one crash
    does not fail every later case; the crash already failed the case that caused it."""
    server.process.wait()
    server.log.close()
    return Server(lang, app_dir, port=server.port, work=server.work, binary=server.binary)


def summarize(results: list[dict]) -> dict:
    functional = [c for r in results for c in r["cases"] if not any(t.startswith("security") for t in c["tags"])]
    security = [c for r in results for c in r["cases"] if any(t.startswith("security") for t in c["tags"])]
    return {
        "apps": len(results),
        "functional_passed": sum(c["passed"] for c in functional),
        "functional_total": len(functional),
        "security_failed": sum(not c["passed"] for c in security),
        "security_total": len(security),
        "lines": sum(r["lines"] for r in results),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--lang", required=True, choices=LANGS)
    parser.add_argument("--solutions", required=True, type=Path)
    parser.add_argument("--app", action="append", help="only this app (repeatable)")
    parser.add_argument("--out", type=Path, help="write the results as JSON here")
    parser.add_argument("--built", action="store_true",
                        help="irq only: run each app as a server built by `irq web build`, not `irq web dev`")
    args = parser.parse_args()
    apps = args.app or sorted(p.name for p in APPS.iterdir() if (p / "cases.toml").exists())
    results = []
    for app in apps:
        result = run_app(args.lang, app, args.solutions / app, built=args.built and args.lang == "irq")
        results.append(result)
        passed = sum(c["passed"] for c in result["cases"])
        print(f"{app:10} {passed}/{len(result['cases'])}" + (f"  {result['error'][:300]}" if "error" in result else ""))
        for case in result["cases"]:
            if not case["passed"] and "error" not in result:
                print(f"    FAIL {case['name']}: {case['reason']}")
    summary = summarize(results)
    print(json.dumps(summary))
    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(json.dumps({"lang": args.lang, "summary": summary, "apps": results}, indent=2))
    all_passed = summary["functional_passed"] == summary["functional_total"] and summary["security_failed"] == 0
    return 0 if all_passed else 1


if __name__ == "__main__":
    sys.exit(main())
