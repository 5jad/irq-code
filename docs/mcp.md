# `irq mcp`: IRQ for AI agents

`irq mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server on
stdin/stdout. An agent (Claude, an IDE assistant, any MCP client) can use it to write IRQ,
check it, see **what the code is allowed to do before it runs**, and run it in a sandbox.

## Why

An agent that writes and runs code is one prompt injection away from code that reads
secrets or sends data out. In most languages you only find out what a program does by
reading all of it, or by running it.

In IRQ a function can only use the capabilities it receives as parameters
(`out: Stdout`, `env: Env`, `clock: Clock`), and code cannot create one. So the signature
of the function you call is a complete list of what the call can reach. `irq_manifest`
shows that list, and `irq_run` refuses to run a function whose capabilities nobody
granted. A person approves five lines of signature instead of reading two hundred lines
of body.

## Setup

Any MCP client that starts a stdio server:

```json
{
  "mcpServers": {
    "irq": { "command": "irq", "args": ["mcp"] }
  }
}
```

With Claude Code: `claude mcp add irq -- irq mcp`.

## Tools

| Tool | Input | Answer |
| --- | --- | --- |
| `irq_guide` | — | the language guide for models (`irq prompt`) |
| `irq_check` | `source` | `irq check` JSON: `ok`, or diagnostics with exact fixes |
| `irq_manifest` | `source` | per function: `capabilities`, `reads`, `writes`, `errors`, `requires`, `ensures`; and the `capabilities` of the module's public functions together |
| `irq_run` | `source`, `function`, `args`, `grant`, `stdin`, `env`, `steps`, `timeout_ms` | `{"status":"ok","value":...,"stdout":...,"stderr":...}`, `err`, `trap`, `needs_grant`, `unavailable`, `timeout` or `resource_limit` |
| `irq_test` | `source` | `irq test` JSON for the module's `test` blocks |
| `irq_verify` | `source` | `irq verify` JSON (needs `z3` on the server's `PATH`, or `IRQ_Z3`) |

`args` are the function's non-capability arguments in order, written as on the command
line ([guide](guide.md#passing-arguments-to-run--interpret)): numbers, `true`/`false`,
plain text, or JSON for lists, maps, structs and enums.

A manifest entry:

```json
{"name": "home", "public": true,
 "signature": "pub fn home(env: Env, out: Stdout) -> () | err(IoError)",
 "capabilities": ["Env", "Stdout"], "reads": ["env"], "writes": ["io"],
 "errors": ["IoError"], "requires": null, "ensures": null}
```

## Granting capabilities

`irq_run` runs a function only when every capability it takes is listed in `grant`.
Otherwise nothing runs and the answer says what is missing:

```json
{"status": "needs_grant", "function": "home", "missing": ["Env", "Stdout"],
 "message": "`home` takes Env, Stdout; nothing ran. Ask the user whether to grant it, ..."}
```

The agent is expected to show the user the manifest and ask. What each grant gives:

| Capability | In the sandbox |
| --- | --- |
| `Stdout`, `Stderr` | printed text is captured and returned (up to 64 KiB each) |
| `Stdin` | reads the `stdin` text of the call |
| `Env`, `Secrets` | see only the `env` variables of the call, never the server's |
| `Clock` | the real clock |
| `Db`, `Http`, `Mail`, `Uploads`, `Events`, `Sandbox`, `CurrentUser`, `Dir` | not provided: `unavailable` |

## The sandbox

Every tool call runs in its own child `irq` process:

- an **empty environment** (plus the call's `env` when `Env` or `Secrets` is granted);
- **stdin** is the call's `stdin` text, never the server's (which carries the protocol);
- a **step budget** (`steps`, default 10 000 000) and the interpreter's call-depth limit,
  which end in a `StepLimit` trap. Building text costs one step per 16 bytes and no text
  may pass 256 MiB, so text that doubles in a loop stops at a few hundred MiB on any host;
- a **wall-clock timeout** (`timeout_ms`, default 10 s, at most 60 s): `timeout`;
- a **CPU-time limit** on Unix, and on Linux **1 GiB of address space**: a program that
  allocates without bound ends with `resource_limit`.

A crash, an endless loop or a memory bomb ends that child, never the server. The source
is written to a temporary directory that is removed after the call; diagnostics call it
`main.irq`.

## Limits

- Single modules only; `use` of other modules is not resolved.
- The interpreter has no file, network or database IO, so `irq_run` cannot run code that
  needs them. Run those through `irq run` or an irq-web app, where the host grants them.
- macOS has no memory cap (it does not let a process limit its address space) and
  Windows has neither cap; the step budget and timeout still apply.
