#!/usr/bin/env python3
"""Validates docs/llm/irq.gbnf against real programs (needs `pip install lark`).

The GBNF grammar is translated to an equivalent Lark grammar and parsed with an
Earley parser. Every program the compiler accepts (benchmark references, examples,
the LLM guide's example) must parse; known-invalid programs must not. Each invalid
sample is also checked to be rejected by `irq check`, so the two stay aligned.
"""
import re
import subprocess
import sys
from pathlib import Path

from lark import Lark
from lark.exceptions import LarkError

ROOT = Path(__file__).resolve().parent.parent
GBNF = ROOT / "docs" / "llm" / "irq.gbnf"


def gbnf_to_lark(text: str) -> str:
    out = []
    for line in text.splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        name, body = line.split("::=", 1)
        name = "start" if name.strip() == "root" else name.strip().replace("-", "_")
        out.append(f"{name}: {translate_body(body.strip())}")
    return "\n".join(out) + "\n"


def translate_body(body: str) -> str:
    tokens, i = [], 0
    while i < len(body):
        ch = body[i]
        if ch.isspace():
            i += 1
        elif ch == '"':
            j = i + 1
            while body[j] != '"':
                j += 2 if body[j] == "\\" else 1
            tokens.append(body[i : j + 1])
            i = j + 1
        elif ch == "[":
            j = i + 1
            while body[j] != "]":
                j += 2 if body[j] == "\\" else 1
            tokens.append("/" + body[i : j + 1] + "/")
            i = j + 1
        elif ch in "()|*+?":
            tokens.append(ch)
            i += 1
        else:
            match = re.match(r"[A-Za-z0-9-]+", body[i:])
            tokens.append(match.group(0).replace("-", "_"))
            i += match.end()
    return " ".join(tokens)


def irq_rejects(source: str) -> bool:
    binary = ROOT / "target" / "release" / "irq"
    if not binary.exists():
        subprocess.run(["cargo", "build", "--release", "-q", "-p", "irq"], cwd=ROOT, check=True)
    path = ROOT / "target" / "grammar_sample.irq"
    path.write_text(source)
    return subprocess.run([str(binary), "check", str(path)], capture_output=True).returncode != 0


VALID_SNIPPETS = [
    "mod m\nstruct P\n  x: i64\n  tags: list<str>\nfn f(p: P) -> P\n  body:\n    let mut q: P = P(x: p.x + 1, tags: [])\n    q.x = len(q.tags)\n    return q\n",
    "mod m\nfn f(xs: list<str>) -> u64 | err(OutOfBounds, Empty)\n  requires: len(xs) > 0\n  body:\n    let mut n: u64 = 0\n    for x in xs:\n      if x == \"\":\n        continue\n      n = n + len(x)\n    return ok(n)\n",
]

INVALID = {
    "tab indentation": "mod m\nfn f() -> i32\n  body:\n\treturn 1\n",
    "missing body": "mod m\nfn f() -> i32\n  requires: true\n",
    "missing colon": "mod m\nfn f(x: bool) -> i32\n  body:\n    if x\n      return 1\n    return 0\n",
    "trailing comment": "mod m\nfn f() -> i32\n  body:\n    return 1 # one\n",
    "chained comparison": "mod m\nfn f(a: i32) -> bool\n  body:\n    return 1 < a < 3\n",
    # Unknown type names (e.g. `float`) parse, since any name may be a struct; the
    # checker rejects them. A malformed generic type does not parse:
    "malformed list type": "mod m\nfn f(x: list<i32) -> i32\n  body:\n    return 1\n",
    "dangling else": "mod m\nfn f() -> i32\n  body:\n    else:\n      return 1\n",
    "statement outside function": "mod m\nreturn 1\n",
    "no space after comma": "mod m\nfn f(a: i32,b: i32) -> i32\n  body:\n    return a\n",
    "struct field without type": "mod m\nstruct P\n  x\nfn f() -> i32\n  body:\n    return 1\n",
    "sections out of order": "mod m\nfn f() -> i32\n  ensures: true\n  requires: true\n  body:\n    return 1\n",
}


def parses_in_compiler(source: str) -> bool:
    """True when `irq check` accepts the program (parse and type check)."""
    binary = ROOT / "target" / "release" / "irq"
    path = ROOT / "target" / "grammar_mutant.irq"
    path.write_text(source)
    return subprocess.run([str(binary), "check", str(path)], capture_output=True).returncode == 0


def superset_fuzz(parser, sources: list[str], mutants: int = 1500) -> int:
    """Every mutant the compiler parses must also be accepted by the grammar."""
    import random

    rng = random.Random(20261125)
    alphabet = [" ", "  ", "\n", "(", ")", ":", ",", "-", "x", "0", "#", "else:", "try ", "[]"]
    failures = accepted = 0
    for _ in range(mutants):
        source = rng.choice(sources)
        position = rng.randrange(len(source))
        if rng.random() < 0.5:
            mutant = source[:position] + rng.choice(alphabet) + source[position:]
        else:
            mutant = source[:position] + source[position + 1 :]
        if not mutant.endswith("\n") or not parses_in_compiler(mutant):
            continue
        accepted += 1
        try:
            parser.parse(mutant)
        except LarkError as error:
            failures += 1
            print(f"grammar rejects a program the compiler parses:\n{mutant}\n{str(error).splitlines()[0]}")
    print(f"superset fuzz: {accepted} compiler-accepted mutants checked")
    return failures


def main() -> int:
    grammar = gbnf_to_lark(GBNF.read_text())
    parser = Lark(grammar, parser="earley", lexer="dynamic", ambiguity="resolve")
    valid = (
        sorted((ROOT / "bench" / "reference" / "irq").glob("*.irq"))
        + sorted((ROOT / "examples").glob("*.irq"))
        + sorted((ROOT / "examples").glob("*/src/*.irq"))
        + sorted((ROOT / "examples" / "cli").glob("*.irq"))
    )
    guide = (ROOT / "docs" / "llm" / "irq-llm-guide.md").read_text()
    guide_example = guide[guide.index("## Complete example") :].split("```")[1].lstrip("\n")
    samples = [(str(p.relative_to(ROOT)), p.read_text()) for p in valid]
    samples += [("llm guide example", guide_example)]
    samples += [(f"snippet {i}", s) for i, s in enumerate(VALID_SNIPPETS)]
    failures = 0
    for name, source in samples:
        source = source if source.endswith("\n") else source + "\n"
        try:
            parser.parse(source)
        except LarkError as error:
            failures += 1
            print(f"REJECTED valid program {name}: {str(error).splitlines()[0]}")
    for name, source in INVALID.items():
        try:
            parser.parse(source)
            failures += 1
            print(f"ACCEPTED invalid program: {name}")
        except LarkError:
            pass
        if not irq_rejects(source):
            failures += 1
            print(f"compiler accepted a sample the grammar rejects: {name}")
    failures += superset_fuzz(parser, [source for _, source in samples])
    print(f"{len(samples)} valid programs, {len(INVALID)} invalid programs, {failures} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
