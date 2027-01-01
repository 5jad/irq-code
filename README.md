<div align="center">

# IRQ

**A small, strict programming language built so that AI-written code is easy to check and
hard to get silently wrong.**

[![CI](https://github.com/5jad/irq-code/actions/workflows/ci.yml/badge.svg)](https://github.com/5jad/irq-code/actions/workflows/ci.yml)
![version](https://img.shields.io/badge/version-1.0.0--rc.1-blue)
![rust](https://img.shields.io/badge/rust-1.88%2B-orange)
![unsafe](https://img.shields.io/badge/unsafe-forbidden-success)
![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-lightgrey)

[**Language guide**](docs/guide.md) ·
[Specification](docs/spec.md) ·
[Guide for AI models](docs/llm/irq-llm-guide.md) ·
[Benchmark](bench/README.md) ·
[العربية](README.ar.md)

</div>

---

```irq
mod bank

pub fn withdraw(balance: u64, amount: u64) -> u64 | err(InsufficientFunds)
  requires: amount > 0
  ensures: result < balance
  body:
    if amount > balance:
      return err(InsufficientFunds)
    return ok(balance - amount)
```

```console
$ irq run bank.irq withdraw 100 30
{"status":"ok","value":70}
$ irq run bank.irq withdraw 100 300
{"status":"err","error":"InsufficientFunds"}
$ irq run bank.irq withdraw 100 0
{"status":"trap","trap":"ContractViolation"}
$ irq verify bank.irq     # the `ensures` holds for every input, proven by Z3
{"status":"ok","kind":"verify","solver":true,"functions":[{"function":"withdraw","obligations":1,"verdict":"proven"}]}
```

## Why IRQ

Language models write code fast, but the bugs they write are quiet ones: an unhandled
`None`, an integer that wraps around, a file path that escapes its folder, an error that
nobody checked. IRQ is designed so that **these mistakes either do not compile or stop the
program loudly**, and so that a model can repair its own code by reading the compiler's
answer.

| | IRQ |
| --- | --- |
| **Errors are part of the type** | `-> u32 \| err(NotADigit)`. A call that can fail cannot be used until it is handled with `try` or `match`. There are no exceptions and no `null`. |
| **Arithmetic never wraps** | Overflow, division by zero and out-of-bounds stop the program with a trap. `checked_add` and friends turn overflow into an ordinary error when it is expected. |
| **Contracts that run and can be proven** | `requires` / `ensures` are checked at run time, and `irq verify` proves them for all inputs with Z3, or prints a real counterexample. |
| **No ambient authority** | Files are reachable only through a `Dir` capability handed in by the host, and `reads: fs` / `writes: fs` are enforced across the call graph. |
| **Everything is a value** | Lists, strings and structs are copied on assignment: no aliasing, no references, no shared mutable state. |
| **One way to write it** | Explicit types on every `let`, one loop per purpose, one canonical format (`irq fmt`). |
| **Built for machines too** | Every command prints JSON with stable error codes, exact byte spans and machine-applicable fixes (`irq fix`). A GBNF grammar enables constrained decoding. |

> IRQ is an experiment with a measurable question: **do models write more correct code in
> IRQ than in Python or Rust?** The [benchmark](bench/README.md) that answers it (100 tasks,
> 755 edge-case tests, reference solutions in all three languages) is ready; the first run
> against real models is the gate for 1.0.

## Quick start

Install `irq` with one command. The script downloads the release binary for your
machine (Linux x86_64, macOS arm64, Windows x86_64) and checks its SHA-256 against the
release's `SHA256SUMS` before installing anything:

```sh
curl -fsSL https://raw.githubusercontent.com/5jad/irq-code/main/install.sh | sh     # Linux, macOS
irm https://raw.githubusercontent.com/5jad/irq-code/main/install.ps1 | iex          # Windows PowerShell
```

`IRQ_VERSION=v1.0.0-rc.1` picks a release (the default is the latest final release, which
skips release candidates), and `IRQ_INSTALL_DIR` picks the folder (default
`~/.irq/bin`). You can also download a binary from the
[releases](https://github.com/5jad/irq-code/releases) page.

Some commands need Rust and some do not:

- **No Rust needed:** `irq check`, `irq interpret`, `irq fmt`, `irq lsp`, `irq web dev`
  and `irq web test`.
- **Rust needed:** `irq run`, `irq build` and `irq web build`, which compile to native
  code with `rustc` ([Rust 1.88+](https://rustup.rs)).
- **Z3 needed:** `irq verify` only.

To build `irq` from source:

```sh
git clone https://github.com/5jad/irq-code.git
cd irq-code
cargo install --locked --path crates/irq-cli     # installs the `irq` command
```

Write `hello.irq`:

```irq
mod hello

pub fn greet(name: str) -> str
  body:
    return "Hello, " + name + "!"
```

```sh
irq check hello.irq                # {"status":"ok",...}
irq run hello.irq greet World      # {"status":"ok","value":"Hello, World!"}
irq interpret hello.irq greet IRQ  # same, on the reference interpreter (no rustc)
```

To try IRQ without installing it, build the [playground](playground/README.md): the
checker and interpreter run in the browser as WebAssembly. The language's
[site](site/README.md), itself an irq-web app, serves it with the install steps and
guides in English and Arabic. [IRQ AI](irq-ai/README.md) is a chat site written the same
way: every answer that computes comes with an IRQ program, checked, run and proved.

Then read the **[language guide](docs/guide.md)**: it covers every feature with tested
examples, the full toolchain, every error code, common mistakes and a cookbook.

## A tour in one file

```irq
mod tour

pub struct Item
  name: str
  price: u64

pub fn total(items: list<Item>) -> u64 | err(Overflow)
  body:
    let mut sum: u64 = 0
    for item in items:
      sum = try checked_add(sum, item.price)
    return ok(sum)

pub fn parse_price(text: str) -> u64 | err(InvalidNumber, Overflow)
  body:
    let n: i64 = try parse_i64(text)
    return ok(try to_u64(n))

pub fn cheapest(items: list<Item>) -> str | err(NotFound)
  body:
    match get(items, 0):
      ok(first):
        let mut best: Item = first
        for item in items:
          if item.price < best.price:
            best = item
        return ok(best.name)
      err(empty):
        return err(NotFound)

pub fn demo() -> u64 | err(Overflow)
  body:
    let mut cart: list<Item> = []
    cart = push(cart, Item(name: "tea", price: 3))
    cart = push(cart, Item(name: "book", price: 12))
    return ok(try total(cart))
```

- `try` passes an error up to the caller; `match` handles each outcome.
- `get` can fail with `OutOfBounds`, so it needs `try` or `match`. Inside
  `while i < len(xs):` the compiler proves the index is valid and neither is needed.
- `to_u64` from a signed number can lose data, so it is fallible too.

## Toolchain

| Command | Purpose |
| --- | --- |
| `irq check file.irq` | Type-check one module, JSON diagnostics |
| `irq check-project dir` | Check a multi-module project (`irq.toml`) |
| `irq run file.irq fn args...` | Compile through Rust and run a function |
| `irq interpret file.irq fn args...` | Run on the reference interpreter |
| `irq run-project dir module fn args...` | Run a function of a project |
| `irq verify file.irq` | Prove contracts with Z3: `proven` / `refuted` + counterexample / `unknown` |
| `irq fmt file.irq` | Canonical formatting (keeps comments) |
| `irq fix [--write] file.irq` | Apply the machine fixes from the diagnostics (print, or save with `--write`) |
| `irq lsp` | Language server: diagnostics, formatting, go to definition, hover |
| `irq mcp` | MCP server for AI agents: check code, show which capabilities it needs, run it only with the ones granted, in a sandbox ([`docs/mcp.md`](docs/mcp.md)) |
| `irq prompt` | Print the compact guide to put in a model's prompt |
| `irq build --bin file.irq name` | Build `pub fn main` into a native command-line program |
| `irq web new/add/check/map/explain/dev/build/serve` | HTTP APIs from a folder of features ([`docs/web.md`](docs/web.md)) |
| `irq emit-rust file.irq`, `irq build file.irq out.rlib` | Inspect or build the generated Rust |

Results are one JSON line, with exit codes `0` ok, `1` declared error or compile error,
`2` usage error, `3` trap, `4` timeout. Details in the
[guide, §19](docs/guide.md#19-toolchain-reference). Editor setup for Helix, Neovim and VS
Code: [`docs/editors.md`](docs/editors.md).

## For AI agents

- Put the output of `irq prompt` ([`docs/llm/irq-llm-guide.md`](docs/llm/irq-llm-guide.md))
  in the system prompt. It describes the whole language in about 200 lines.
- Constrain decoding with [`docs/llm/irq.gbnf`](docs/llm/irq.gbnf) (llama.cpp format; tested
  to accept every program the compiler accepts).
- Loop: generate → `irq check` → read `diagnostics` (or run `irq fix`) → repeat → `irq run`
  / `irq verify`.
- The checklist of rules is in [the guide, §23](docs/guide.md#23-rules-for-ai-code-generators).

## How it works

```text
source → lexer → parser → AST → checker (types, errors, effects, contracts) → typed HIR
                                                                               ├→ Rust backend → rustc → native
                                                                               ├→ reference interpreter
                                                                               └→ SMT encoding → Z3 (irq verify)
```

| Crate | Role |
| --- | --- |
| `irq-lexer`, `irq-parser` | Tokens with exact spans; error-recovering parser; formatter |
| `irq-check`, `irq-hir` | Type, error, effect and flow checking; typed HIR |
| `irq-codegen-rust` | Rust code generation and the runtime (checked arithmetic, `Dir`) |
| `irq-interp` | Reference interpreter that defines the semantics |
| `irq-verify` | Contract verification through SMT-LIB 2 |
| `irq-project`, `irq-diagnostics`, `irq-cli` | Projects, JSON diagnostics, the `irq` command and LSP |

The compiler has no runtime dependencies beyond the Rust standard library (plus
`serde_json` in the CLI), and every crate is `#![forbid(unsafe_code)]`.

**How it is tested:** 160+ tests, run on Linux, macOS and Windows in CI. They include:

- differential testing of the Rust backend against the interpreter on thousands of random
  inputs;
- differential testing of the parser against the previous parser;
- formatter meaning-preservation and idempotence on mutated programs;
- verifier counterexamples replayed at run time;
- grammar fuzzing of the GBNF;
- a check that every example in the documentation compiles.

## Status

IRQ **1.0.0-rc.1** is the first release candidate for 1.0. The language is what 1.0 is
meant to freeze ([the compatibility policy](docs/release-1.0.md)); only fixes are planned
before 1.0. The final 1.0 waits for the benchmark run on real models. Changes are recorded
in [`CHANGELOG.md`](CHANGELOG.md).

- **Works today:** everything described in the [guide](docs/guide.md): integers, `bool`,
  `str`, lists, key-ordered maps, structs, enums with exhaustive `match`, `opt<T>` instead
  of null, generics, new types (`type Email = str`), JSON, modules, explicit errors, contracts, capabilities for files, terminal,
  environment and clock, command-line programs, static verification of loop-free code,
  formatter, LSP, the `irq-web` framework.
- **Not yet:** traits, tuples, `char`, `irq verify` for lists, strings and enums. See the [roadmap](TODO.md) and [the road to 1.0](docs/release-1.0.md).
- **Security model:** file access is confined at the language level, not by an OS sandbox.
  Read [`docs/threat-model.md`](docs/threat-model.md) and [`SECURITY.md`](SECURITY.md).

## Documentation

| Document | Contents |
| --- | --- |
| [Language guide](docs/guide.md) | Learn and use IRQ: every feature, the tools, errors, cookbook |
| [Web apps](docs/web.md) | `irq-web`: features, routes from files, JSON APIs, the server |
| [Specification](docs/spec.md) | Condensed normative reference (Arabic) |
| [Guide for AI models](docs/llm/irq-llm-guide.md) | Compact prompt (`irq prompt`) |
| [Grammar (EBNF)](docs/implemented-subset.ebnf) · [GBNF](docs/llm/irq.gbnf) | Formal syntax |
| [Diagnostics schema](docs/diagnostic.schema.json) | JSON Schema of compiler output |
| [Project format](docs/project-format.md) | `irq.toml` |
| [Threat model](docs/threat-model.md) | What the file capability does and does not guarantee |
| [Design decisions](docs/decisions.md) · [Architecture](docs/architecture.md) | Why things are the way they are |
| [Research](docs/ai-code-risk-research.md) | The AI-code failure modes IRQ targets |
| [Framework study](docs/framework/00-README.md) | Proposed plan for `irq-web`: platform choice, architecture, layout, roadmap (Arabic) |

## Contributing

```sh
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
python3 bench/run.py --lang irq --solutions bench/reference/irq   # after cargo build --release
```

A language change needs, in the same pull request:

- the specification updated;
- tests for both the accepted and the rejected forms;
- agreement between the interpreter and the Rust backend.

The roadmap is [`TODO.md`](TODO.md).

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT),
at your option. Unless you state otherwise, any contribution you submit for inclusion is
licensed the same way, without any additional terms or conditions.
