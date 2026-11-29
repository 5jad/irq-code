#!/usr/bin/env python3
"""Checks that the hidden cases catch real mistakes, not only that references pass.

    python3 bench/web/selftest.py

Each mutant is a reference app with one bug planted by a text replacement: a missing
owner check, SQL built from strings, an unescaped page, a missing role check. The
runner must fail the named case for every mutant. A mutant that passes means the cases
have a blind spot; a replacement that no longer applies means the reference changed
and the mutant must be updated. The IRQ column of the benchmark has fewer mutants
because most of these bugs do not compile in IRQ, which is the claim being measured,
so the IRQ mutants are the ones the language still allows.
"""
from __future__ import annotations

import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

WEB = Path(__file__).resolve().parent
sys.path.insert(0, str(WEB))
import run  # noqa: E402

# (language, app, file in the app, old text, new text, case that must fail)
MUTANTS = [
    ("fastapi", "todo", "main.py",
     '"SELECT id, title, done FROM tasks WHERE id = ? AND owner = ?", (record_id(id), owner)',
     '"SELECT id, title, done FROM tasks WHERE id = ?", (record_id(id),)',
     "another user cannot read the task"),
    ("fastapi", "todo", "main.py",
     'c.execute("INSERT INTO tasks (owner, title) VALUES (?, ?)", (user.id, body.title))',
     'c.execute(f"INSERT INTO tasks (owner, title) VALUES ({user.id}, \'{body.title}\')")',
     "a title is stored as written, even when it looks like SQL"),
    ("fastapi", "blog", "main.py",
     "<p>{e(post['content'])}</p>",
     "<p>{post['content']}</p>",
     "the page shows markup as text, never as HTML"),
    ("fastapi", "shop", "main.py",
     "if not 1 <= body.quantity <= 100:",
     "if body.quantity > 100:",
     "a negative quantity cannot add stock"),
    ("fastapi", "expenses", "main.py",
     'rows = c.execute("SELECT id, amount, category FROM expenses WHERE owner = ? ORDER BY id", (user.id,))',
     'rows = c.execute("SELECT id, amount, category FROM expenses ORDER BY id")',
     "Ada's list holds only hers"),
    ("express", "guestbook", "server.js",
     'app.delete("/entries/:id", admin, route(',
     'app.delete("/entries/:id", route(',
     "removing needs a token"),
    ("express", "links", "server.js",
     'const schemeOk = ["https://", "http://"].some((p) => url.startsWith(p) && url.length > p.length);',
     "const schemeOk = url.length > 0;",
     "a javascript: link is refused"),
    ("express", "library", "server.js",
     'if (row.holder !== req.user.id) throw new ApiError(409, "NotBorrowed");',
     'if (row.holder === null) throw new ApiError(409, "NotBorrowed");',
     "Ada cannot return Bob's book"),
    ("express", "notes", "server.js",
     'if (note.owner !== caller) throw new ApiError(403, "NotOwner");',
     "",
     "but cannot change it"),
    ("express", "polls", "server.js",
     'if (db.prepare("SELECT 1 FROM votes WHERE poll = ? AND voter = ?").get(poll.id, req.user.id)) {\n      throw new ApiError(409, "AlreadyVoted");\n    }',
     "",
     "Ada cannot vote twice"),
    # IRQ: owner checks and role checks are still the programmer's to write (S12).
    ("irq", "todo", "app/tasks/service.irq",
     '"SELECT id, title, done FROM tasks WHERE id = ? AND owner = ?", [id, owner]',
     '"SELECT id, title, done FROM tasks WHERE id = ? AND owner = owner", [id]',
     "another user cannot read the task"),
    ("irq", "bookings", "app/bookings/service.irq",
     "WHERE room = ? AND start < ? AND ? < end LIMIT 1",
     "WHERE room = ? AND start = ? AND ? = end LIMIT 1",
     "an overlapping booking is refused"),
    ("irq", "shop", "app/products/routes/index.irq",
     "  auth: role(admin)\n  writes: db",
     "  auth: user\n  writes: db",
     "only the admin adds products"),
]


# The same kinds of bugs written in IRQ: `irq web check` must refuse each one, so it
# never runs. (app, file, old text, new text, words the diagnostic must contain)
REJECTED = [
    ("todo", "app/tasks/service.irq",
     'try insert(db, "INSERT INTO tasks (owner, title) VALUES (?, ?)", [owner, t])',
     'try insert(db, "INSERT INTO tasks (owner, title) VALUES (" + to_str(owner) + ", \'" + t.value + "\')", [])',
     "literal"),
    ("blog", "app/posts/routes/[id]/page.irq",
     'element("p", {}, [text(post.content)])',
     'element("p", {}, [post.content])',
     "Html"),
    ("links", "app/links/routes/[id]/page.irq",
     'element("a", {"href": found.url}, [text(found.url)])',
     'element("a", {"href": found.url, "onclick": found.url}, [text(found.url)])',
     "onclick"),
    ("todo", "app/tasks/routes/all.irq",
     "  auth: role(admin)\n",
     "",
     "auth"),
]


def check_rejected() -> list[str]:
    failures = []
    for app, file, old, new, needle in REJECTED:
        with tempfile.TemporaryDirectory(prefix="irq_bench_rejected_") as tmp:
            copy = Path(tmp) / app
            shutil.copytree(WEB / "reference" / "irq" / app, copy)
            path = copy / file
            text = path.read_text()
            if text.count(old) != 1:
                failures.append(f"irq/{app}: the replacement no longer applies to {file}")
                continue
            path.write_text(text.replace(old, new))
            done = subprocess.run([run.irq_binary(), "web", "check", str(copy)], capture_output=True, text=True)
            refused = done.returncode != 0 and needle.lower() in done.stdout.lower()
            print(f"{'refused' if refused else 'ALLOWED':7} irq      {app:10} {file}: needs {needle!r}")
            if not refused:
                failures.append(f"irq/{app}: `irq web check` did not refuse the bug in {file}: {done.stdout[:300]}")
    return failures


def check_repair_loop() -> list[str]:
    """generate.py: a program that does not start gets its own error back, never the
    cases, and the next answer is used."""
    import importlib.util

    spec = importlib.util.spec_from_file_location("irq_web_bench_generate", WEB / "generate.py")
    generate = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(generate)
    good = generate.MockModel("irq", "todo").complete("", [])["text"]
    broken = good.replace("  auth: user\n", "", 1)

    class TwoAnswers:
        def __init__(self):
            self.prompts = []

        def complete(self, system, messages):
            self.prompts.append(messages[-1]["content"])
            text = broken if len(self.prompts) == 1 else good
            return {"text": text, "refused": False, "usage": {"input": 1, "output": 1}, "fallback": False}

    model = TwoAnswers()
    with tempfile.TemporaryDirectory(prefix="irq_bench_repair_") as tmp:
        record = generate.solve("irq", "todo", Path(tmp) / "todo", model, repair=2)
    problems = []
    if not (record["started"] and record["attempts"] == 2):
        problems.append(f"repair loop: expected a start on attempt 2, got {record}")
    elif "auth" not in model.prompts[1] or "another user" in model.prompts[1]:
        problems.append("repair loop: the feedback should name the start-up error and no case")
    print(f"{'ok' if not problems else 'FAILED':7} repair loop: the start-up error goes back, the second answer starts")
    return problems


def main() -> int:
    failures = check_rejected() + check_repair_loop()
    for lang, app, file, old, new, case_name in MUTANTS:
        with tempfile.TemporaryDirectory(prefix="irq_bench_mutant_") as tmp:
            solutions = Path(tmp) / lang
            source = WEB / "reference" / lang
            shutil.copytree(source / app, solutions / app)
            # The FastAPI and Express references import a shared module one level up.
            for shared in ("common.py", "common.js"):
                if (source / shared).exists():
                    shutil.copy(source / shared, solutions / shared)
            path = solutions / app / file
            text = path.read_text()
            if text.count(old) != 1:
                failures.append(f"{lang}/{app}: the replacement no longer applies to {file}")
                continue
            path.write_text(text.replace(old, new))
            result = run.run_app(lang, app, solutions / app)
            if "error" in result:
                # A mutant that does not start proves nothing about the cases.
                failures.append(f"{lang}/{app}: the mutant did not start: {result['error'][:300]}")
                continue
            cases = {c["name"]: c for c in result["cases"]}
            target = cases.get(case_name)
            caught = target is not None and not target["passed"]
            status = "caught" if caught else "MISSED"
            print(f"{status:7} {lang:8} {app:10} {case_name}")
            if not caught:
                failures.append(f"{lang}/{app}: {case_name!r} passed with the bug planted"
                                + (f" ({result.get('error', '')[:300]})" if "error" in result else ""))
    for failure in failures:
        print("FAIL", failure)
    total = len(MUTANTS) + len(REJECTED) + 1
    print(f"{total - len(failures)}/{total} checks passed (planted bugs caught or refused, repair loop)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
