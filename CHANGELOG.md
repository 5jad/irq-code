# Changelog

Versions before 1.0 may change the language; each entry links the normative change.
The current, consolidated specification is [`docs/spec.md`](docs/spec.md).

## 1.0.0-rc.1 — 2027-01-01

The first release candidate for 1.0. The language here is what 1.0 is meant to freeze
under [the compatibility policy](docs/release-1.0.md); until 1.0 only fixes are planned.
The four decisions that were open are settled without a breaking change
([`docs/decisions-1.0.md`](docs/decisions-1.0.md)): `Result` and `parallel` stay reserved
for 1.x, `check` is special only after a `type` line, and the generic bounds stay `Ordered`
and `Number`. The final 1.0 waits for the benchmark on real models. Known gaps accepted for
this candidate: the check-then-open race on files (TOCTOU) and no memory limit inside the
language ([details](docs/release-1.0.md)). Release candidates are published as
pre-releases, so the installers keep giving the latest final release unless
`IRQ_VERSION=v1.0.0-rc.1` is set.

- **A language-model inference engine written in IRQ** ([`irq-ai/engine/llm.irq`](irq-ai/engine/llm.irq)).
  It runs Llama-architecture models in the llama2.c format: the SentencePiece tokenizer
  (merges and byte fallback, so Arabic works), RMSNorm, rotary positions, grouped
  key/value heads, a key/value cache, SwiGLU, and greedy or top-p sampling. On a tiny
  random model it gives the same tokens as an independent NumPy reference
  (`crates/irq-cli/tests/engine.rs`). Compiled, a 15M-parameter model writes about ten
  tokens a second on one core.
- **The narrator and the balance** ([`irq-ai/engine/memory.irq`](irq-ai/engine/memory.irq),
  study in [`docs/ai/mizan-small.md`](docs/ai/mizan-small.md)). An exact memory of the
  training text beside the small model, mixed by a small learned gate that weighs the
  matched context's length, how many times it was seen, how decisive it is and how sure
  the model is. On held-out Arabic it lowers the small model's perplexity by 24% (6.05 to 4.60), below a
  regular model 3.5 times larger trained for the same time (7.06), and
  every copied span is traced to its paragraph and counted across independent paragraphs.
  The match length also tells when the model is likely wrong.
- **A suffix array for the memory** (`memory.suffix_array`, `memory.save_suffixes`,
  `index` in `evaluate_from` and `evaluate_sources`): the same answers as the hashed tables
  (checked at every position) at 8 bytes per token instead of 64, built in IRQ by prefix
  doubling. For 100 million tokens, built once in 87 seconds and saved, then read with a
  peak of 1.57 GB instead of 13.29 GB, at the same speed and result.
- **Several narrators** (`memory.evaluate_sources`): a running memory of the text read
  so far (each token added after it is predicted), a memory of the nearby text and one of
  everything, weighed by a softmax gate (with one narrator, exactly the earlier gate). All
  three together beat each alone on both kinds of text: perplexity 6.05 to 4.36 on the
  text near the training text and 65 to 14.7 on distant text. The running memory alone
  gives back what nearness gave, by reading the text before.
- **A memory 32 times larger** (`memory.evaluate_from`): on random paragraphs of a part
  of Arabic Wikipedia that no memory holds, perplexity falls with the memory's size, with no
  training: 65 for the model alone, 45 with the original memory, 17 with a memory of 100
  million tokens. On the original held-out text, which neighbours the training text, a larger
  memory does slightly worse: part of the first gain came from that nearness, as the study
  now says.
- **Training beside the memory** (`memory.fit_beside`, `train.gradient_blend`): the model
  trained on the loss of its mixture with the memory (leave-one-out, gradient checked for
  every parameter). A negative result, recorded in the study: the full mixture loss made
  the mix worse (1.589 against 1.527) and a half blend tied (1.526).
- **Training in IRQ** ([`irq-ai/engine/train.irq`](irq-ai/engine/train.irq)). It learns a
  byte-pair vocabulary from text (`learn_vocab`), turns text into tokens
  (`encode_corpus`), and trains the same model the engine runs (`fit`): backpropagation
  through every layer, written out by hand, and Adam. The gradient matches finite
  differences for every parameter, and a trained model gives the engine the same loss to
  the last digit (`agree`). A first Arabic model was trained on Arabic Wikipedia.
- **`irq test-project <dir>`** runs the tests of every module of a project.
- **Binary file writing:** `write_bytes`, `append_bytes`, `append_f32s`, `append_i32s`.
- **Compiled code lends large arguments instead of copying them.** Lists, strings, maps
  and structs passed between IRQ functions are passed by reference (they are immutable,
  so the meaning is unchanged), and a field of a local is read in place. On the engine
  this took 40 tokens of a 15M-parameter model from 7 minutes to 4 seconds.
- **Binary file reading:** `file_size`, `read_f32s`, `read_i32s`, `read_bytes` (a range
  of a file under a `Dir`) and `from_utf8`.

- **IRQ AI, a chat site that proves its answers** ([`irq-ai/`](irq-ai/README.md)). An
  Arabic-first chat written in IRQ with irq-web: accounts, stored conversations, answers
  streamed word by word, light and dark themes. When an answer computes something, the
  model writes an IRQ program; the site checks it (one repair round from the checker's
  diagnostics), runs it in the sandbox and proves its contracts, and shows a proof receipt
  under the answer. Its method page follows verification (Quran 49:6), no word without
  knowledge (17:36) and the isnad; it computes religious dues by the rule given and
  issues no rulings.

- **Mizan, stage 0: IRQ AI answers without a model** ([`irq-ai/app/mizan/`](irq-ai/app/mizan/model.irq),
  [design](docs/ai/mizan.md)). Rules written in IRQ read arithmetic, percentages,
  fractions and splits (in Arabic, Iraqi and English, with Arabic-Indic digits), unit
  conversions and dates, and turn them into IRQ programs that the site checks, runs and
  proves; a split of a whole amount carries a contract the solver proves for every input.
  IRQ code sent as a question is checked (first errors, machine fixes), proved
  (counterexamples of refuted contracts) and run. Facts come from a knowledge memory in
  the database with their sources, a grade per source, and copies of one origin counted
  once. What the rules cannot answer is said plainly, never guessed; a model, if one is
  configured, gets only those questions. This replaces the demo mode.

- **irq-web: headers and longer calls for other services.** `http_get_with(http, url,
  headers)` and `http_post_with(http, url, json, headers)` send a `map<str, str>` of
  headers (an API key from `Secrets`), refusing line breaks and connection headers so a
  request cannot inject one. `[http] timeout_seconds` (up to 300) and `max_reply_kib`
  (up to 16 MiB) let an app wait for a slow service such as a language model
  ([web.md](docs/web.md#headers-http_get_with-and-http_post_with)).
  `http_post_stream(http, url, json, headers, events, topic, paths)` reads a streamed
  reply (server-sent events, as language models send) and passes each piece, found at
  JSON pointers such as `/choices/0/delta/content`, to the browser at once through an
  event stream, then returns the whole text
  ([web.md](docs/web.md#streaming-a-reply-http_post_stream)).
  A route that takes `sandbox: Sandbox` can check, run and verify IRQ source it is given
  (`sandbox_check`, `sandbox_run`, `sandbox_verify`), each in a process of its own with
  an empty environment and capped time and memory, the isolation of `irq mcp`
  ([web.md](docs/web.md#running-code-it-is-given-sandbox)).

- **`irq mcp`: an MCP server for AI agents.** Tools to read the language guide, check a
  module, show what each function may do (its capabilities, effects, errors and
  contracts, read from the signature), run its tests, verify its contracts, and run a
  function in a sandbox **only with the capabilities the user granted**. Each call runs
  in a child process with an empty environment, the caller's stdin, a step budget, a
  timeout, a CPU cap (Unix) and a memory cap (Linux) ([`docs/mcp.md`](docs/mcp.md)).

- **Deep recursion traps instead of crashing.** The interpreter grows its native stack
  as IRQ calls nest, so recursion that hits the call limit ends in a clean
  `step_limit` trap on any thread (a test runner, a server worker) instead of a stack
  overflow that aborted the whole process. Likewise text: building it costs one step
  per 16 bytes and no single text may pass 256 MiB, so `s = s + s` in a loop ends in
  `step_limit` instead of an allocation failure.

- **Generic enums.** `enum Tree<T>` and `pub enum Either<A, B>` take type parameters like
  structs, and are named with their types (`Tree<i64>`). A variant finds `T` from its
  fields or from the expected type (`let t: Tree<i64> = Leaf`, a return type, a list,
  `t == Leaf`); a `match` arm's fields have the argument in place of `T`. JSON,
  `decode_json`, modules, both backends and OpenAPI (`Tree_i64`) support them
  ([guide](docs/guide.md#generic-enums-enum-treet), `examples/generic_enums.irq`).

- **Breaking: more reserved words.** `as`, `continue`, `dec`, `f64`, `in`, `parallel`,
  `pass` and `type` can no longer be names of variables, parameters, functions or types
  (field names may still be anything). The list now lives in one place,
  `irq_ast::RESERVED_WORDS`, used by the parser, `irq web new` and the spec.

- **The spec is complete for 0.10.** [`docs/spec.md`](docs/spec.md) gained constants,
  tests, `dec`, strings and times, and an appendix generated from the compiler's own
  tables (reserved words, every built-in with its errors and effects, error names,
  capabilities, resources, diagnostic codes); a test fails when the two differ.

- **`irq verify` proves loops.** `while` loops and `for i in range(a, b)` loops (with
  `break` and `continue`) are verified with invariants it infers itself, so no annotations
  are needed: comparisons between the variables a loop changes, their values before it,
  `0` and the loop's position, kept when Z3 proves them inductive. A counterexample through
  a loop or a call is now checked by running the function on it, so `refuted` always means
  the run really breaks a contract; otherwise the verdict is `unknown`
  ([guide](docs/guide.md#18-static-verification-with-irq-verify)).

- **A faster interpreter.** `irq interpret`, `irq test`, `irq web dev`/`test` and an
  interpreted `irq web serve` now compile each function to bytecode on its first call
  and run that: in `bench/interp/cpu.irq` it is 4 to 9 times faster than before, and
  string building about 85 times. Answers, traps and errors are
  unchanged (a differential test runs both on thousands of inputs); generic functions
  still run on the tree interpreter, and `IRQ_INTERPRETER=tree` runs everything there.
  The step budget now counts bytecode operations, so a long loop gets further before
  `StepLimit` ([guide](docs/guide.md#19-toolchain-reference)).

- **`s = s + ...` appends in place**, in compiled programs and the interpreter, instead
  of copying the string each time: building a long string in a loop is no longer
  quadratic (300,000 appends: from about 4.5 s to 18 ms compiled). `f64` arithmetic in
  compiled programs is about twice as fast ([numbers](bench/interp/README.md)).

- **`f64`.** A 64-bit floating-point type for measurements, statistics and science, kept
  finite: a result past the range traps with `Overflow`, `/ 0.0` with `DivisionByZero`,
  and there is no NaN or infinity. A decimal literal is an `f64` where the context is
  `f64` (and a `dec` otherwise); `1e-9` is always an `f64`. It never mixes with integers
  or `dec` (`to_f64`, `try to_i64`). New built-ins: `to_f64`, `parse_f64`, `format_f64`,
  `floor`, `ceil`, `round`, `trunc`, `sqrt`, `ln`, `log10`, `exp`, `pow`, `sin`, `cos`,
  `tan`, `atan2`. In irq-web an `f64` is a JSON number, a form, query or path value, and a
  `REAL` / `DOUBLE PRECISION` column. **Breaking:** a user function with one of these
  names now clashes with the built-in
  ([guide](docs/guide.md#floating-point-f64), [spec](docs/spec.md)).

- **`irq web serve` runs without Rust.** It uses a native build kept in
  `<app>/.irq/serve/` (rebuilt only when the app changes), builds one when Rust is
  installed, and otherwise serves the app on the interpreter, loaded once. `--native`
  and `--interpreted` choose explicitly. On Unix the native server replaces the `irq`
  process ([web guide](docs/web.md#running-in-production-irq-web-serve)).

- **Packages.** `[dependencies]` in a project's `irq.toml` takes packages from git at a
  full commit hash, or from a folder. `irq fetch` downloads git packages into
  `.irq/deps` and writes `irq.lock` with a SHA-256 of each package's files; checking
  and running never use the network and refuse files that differ from the lock. Each
  dependency lists the capabilities it may take in `allow`, and a package function that
  asks for any other is refused at load time
  ([guide](docs/guide.md#packages-dependencies), [format](docs/project-format.md)).

- **The language's site** in `site/`: home, install, playground and learn pages, in
  English and Arabic, written in IRQ with irq-web and serving the Wasm playground at
  `/playground`. A new setting, `[web] wasm = true`, lets an app's pages compile
  WebAssembly from `static/` (`'wasm-unsafe-eval'` only); `.wasm` files are sent as
  `application/wasm`, and `irq web audit` lists the setting
  ([site](site/README.md), [settings](docs/web.md#settings-1)).

- **Wasm playground.** `crates/irq-playground` builds the checker, formatter and
  interpreter for `wasm32-unknown-unknown`, and `playground/` is a static page that
  runs them in the browser. What a program prints is shown; an endless loop stops after
  20 million steps. `irq_interp::arguments` now holds the command line's
  argument parsing, so the playground reads arguments exactly as `irq interpret` does
  ([playground](playground/README.md)).

- **One-command install.** `install.sh` (`curl ... | sh`) and `install.ps1` (`irm ... |
  iex`) download the release binary and check its SHA-256 against the release's
  `SHA256SUMS`. A mismatch, or a missing checksum, installs nothing. CI tests both
  scripts against a local release.

- **VS Code extension** in `editors/vscode`: highlighting, plus diagnostics, formatting,
  go to definition and hover from `irq lsp`. CI checks its grammar against every `.irq`
  file in the repository, with VS Code's tokenizer, and packages it
  ([editors](docs/editors.md#vs-code)).

- **Thumbnails.** `thumbnail(uploads, id, 320)` saves a copy of a stored PNG or JPEG,
  320 pixels wide and the same shape, as a new upload when the request succeeds.
  Decoding is limited (8192 pixels a side, 256 MiB), and an unreadable image is
  `err(InvalidImage)`. Built servers depend on the `image` crate (PNG and JPEG only).
  `examples/web/photos` keeps a thumbnail of each photo
  ([web guide](docs/web.md#thumbnails)).

- **Server-sent events.** A `get` route returning `EventStream` (`listen(events,
  topic)`) keeps the connection open. `publish(events, topic, data)` from any route or
  job reaches every listener of that topic, and only if the request succeeds. Streams
  are capped at half of `max_connections`, and slow clients are closed
  ([web guide](docs/web.md#live-updates-server-sent-events)).

- **A generated admin.** `irq web add admin <app>` writes one HTML page per table:
  `auth: role(admin)`, 50 rows a page through `query_page`, in the feature that owns the
  table. Columns whose names look secret (`password`, `hash`, `token`, ...) are left out.
  The command prints the URLs ([web guide](docs/web.md#a-generated-admin-irq-web-add-admin)).

- **One-time tokens.** `issue_token(db, "reset_password", user_id, 30)` gives a token to
  mail; `redeem_token(db, "reset_password", token)` gives the user id once, or
  `InvalidToken`. A token is good only for its literal purpose, until it expires, and
  only the newest per user and purpose; the database keeps only its SHA-256. For
  password resets and email confirmation
  ([web guide](docs/web.md#one-time-tokens-confirming-an-address-resetting-a-password)).

- **Pages from the database.** `let p: Page<Task> = try query_page(db, "SELECT ... ORDER BY
  id", [...], number, size)` fills the app's own struct of `items`, `number` and `more`. It
  adds `LIMIT ? OFFSET ?` itself and reads one row more than the size, so `more` is exact;
  `irq web check` requires `ORDER BY` and refuses the SQL's own `LIMIT`/`OFFSET`. The size
  is kept within 1..1000 ([web guide](docs/web.md#pages-query_page)).

- **Languages.** `[i18n] languages = ["ar", "en"]` in irq.toml and `locales/<code>.toml`
  files of `Key = "text"` make a generated `i18n` module: `i18n.t(lang, i18n.Welcome)`,
  `i18n.dir(lang)` (`rtl`/`ltr`), `i18n.code(lang)`. A key that does not exist is a type
  error; a key a language lacks shows the default's text and is a `missing_translation`
  warning in `irq web check`. A route that takes `lang: i18n.Lang` answers in `?lang=`,
  else the best of `Accept-Language`, else the default; kept pages are kept per language
  ([web guide](docs/web.md#languages-i18n)).

- **Kept pages.** `cache: 5m` on a public `get` route keeps its answer in memory for that
  long (`30s`, `5m`, `1h`, at most a day), with `Cache-Control: public` and an `ETag`
  (`If-None-Match` gets `304`). Any successful change empties the cache. Only `auth: none`
  routes that do not write may use it. The company site keeps its home, about and
  services pages ([web guide](docs/web.md#kept-pages-cache)).

- **Health and metrics.** Every server answers `GET /health` (unless the app has its own
  route there) and `GET /metrics` in the Prometheus format: requests by method, declared
  route and status, a latency histogram, open connections and uptime. `/metrics` answers
  only a client on the same machine without a proxy in between
  ([web guide](docs/web.md#health-and-metrics)).

- **New types.** `type Email = str` (over an integer type, `bool`, `str` or `dec`) makes a
  type that never mixes with its base; an optional `check:` line makes the constructor
  `Email(text)` return `Email | err(InvalidValue)`. Read it with `.value`. JSON, forms,
  route paths and queries, and database rows all run the check, in the interpreter and in
  the built server. The company site uses `shared.Email` and `messages.MessageId`
  ([guide](docs/guide.md#new-types-type-email--str)).

- **Generic structs.** `struct Page<T>` declares a struct with type parameters; it is named
  with its types (`Page<Order>`, `shop.Page<Order>`), built with `Page(items: xs, ...)` (the
  fields or the expected type decide `T`), and its fields have the argument in place of `T`.
  JSON, route answers, OpenAPI (`Page_Order`), the interpreter and the Rust backend all
  support it. The shop example has a paged route, `/products/pages`
  ([guide](docs/guide.md#generic-structs-struct-paget)).

- **Constraints on type parameters.** `fn largest<T: Ordered>(...)` may use `<` `<=` `>` `>=`,
  `sort`, `min`, `max` and a `sort_by` key on a `T`; `fn total<T: Number>(...)` may also use
  `+` `-` `*` and `sum`. Calls must give an integer type or `dec` (`Ordered`: also `str`).
  Overflow traps by the real type in both the interpreter and the Rust backend
  ([guide](docs/guide.md#constraints-t-ordered-and-t-number)).

- **Closures for lists.** `filter(xs, x => cond)`, `map(xs, x => value)`, `any`, `every`,
  `first_where` and `sort_by` take a closure `x => expression` as their last argument;
  `sum(xs)` adds a list. A closure reads the locals around it, changes none and cannot use
  `try`; its effects belong to its function. `sum`, `filter`, `map`, `any`, `every`,
  `first_where` and `sort_by` are now built-in names
  ([guide](docs/guide.md#closures-filter-map-any-every-first_where-sort_by)).

## 0.10.0 — 2026-12-12

- **`irq fix` knows habits of other languages:** `&&`, `||`, `!x`, `+=`, `elif`,
  `True`/`None`/`null`, `String`/`int`/`usize`, `for i in a..b:` and `fn f() -> T:` each
  get a diagnostic that says the IRQ spelling and a machine fix
  ([guide](docs/guide.md#20-diagnostics)).
- **`use geometry as geo`** gives a module a shorter name in one file: `geo.area(...)`,
  `geo.Point`. That file writes it only as `geo.`, and no local may be named `geo`
  ([guide](docs/guide.md#15-modules-and-projects)).
- **`match` gives a value.** `let x: T = match e:`, `x = match e:` and `return match e:` take
  one value per arm, written `Pattern: value` on one line, with the arms and order of the
  `match` statement ([guide](docs/guide.md#a-match-that-gives-a-value)).
- **`pass`** is the whole body of a `match` arm that does nothing. The `x = x` lines in the
  examples and references are gone.
- **`for i in range(a, b):`** counts from `a` up to `b` (excluded) without building a list.
  Both ends have one integer type; `range` is allowed only there. With
  `range(a, len(xs))`, `get(xs, i)` and `set(xs, i, v)` need no `try` while the body does not
  shorten `xs` ([spec §3](docs/spec.md#3-الجمل), [guide](docs/guide.md#counting-for-i-in-rangea-b)).
- **irq-web: keep-alive.** An HTTP/1.1 connection carries up to 100 requests, waiting at
  most 5 seconds between them; near `max_connections` each answer closes its connection.
  Each answer is one write with `TCP_NODELAY`. Locally `/health` went from about 10,000
  to about 75,000 requests a second ([web.md](docs/web.md#what-the-server-enforces)).
- **irq-web: error pages for browsers.** A request with `Accept: text/html` gets an error
  as a page: `static/errors/<status>.html` when the app has one, else a short page of the
  server's own. API clients still get JSON. `/favicon.ico` and `/robots.txt` are served
  from `static/` ([web.md](docs/web.md#error-pages)).
- **irq-web: a rate limit on public writes.** A route with `auth: none` that is not a GET
  (a login, a sign-up, a form) takes `public_writes_per_minute` requests a minute from each
  client (default 20), then answers 429 with `Retry-After`. Built servers only; `dev`
  counts nothing. `behind_proxy = true` counts
  the client from the proxy's `X-Forwarded-For` ([web.md](docs/web.md#what-the-server-enforces)).
- **irq-site:** registering is closed once the admin account exists, and the site runs
  behind a proxy. A deploy guide: [docs/deploy.md](docs/deploy.md).
- `irq fix --write file.irq` saves the fixed source to the file; `irq --help` (also `-h`,
  `help`) prints the commands as plain text and exits 0.
- **Generic functions** ([spec §18](docs/spec.md#18-الدوال-العامة-generics), [guide](docs/guide.md#generic-functions)):
  - `fn first<T>(xs: list<T>) -> opt<T>`. The body is checked once with `T` unknown: its
    values are stored, passed, returned and compared with `==`/`!=`, nothing more.
  - Each call decides `T` from the arguments whose type is known, then from the expected
    type (`let e: list<u64> = empty()`).
  - `pub` generic functions work across modules. The Rust backend emits Rust generics,
    and the interpreter runs them unchanged; `examples/generics.irq` is in the
    differential test.
  - Not yet: generic structs and enums, bounds such as "`T` is a number", a type
    parameter as a map key, and `decode_json`/queries into a type with `T`.

## 0.9.0 — 2026-12-10

The first public preview. The language may still change before 1.0, and the benchmark
that decides 1.0 has not been run on real models yet ([`docs/release-1.0.md`](https://github.com/5jad/irq-code/blob/main/docs/release-1.0.md)).

- **Releases:** prebuilt `irq` binaries for Linux, macOS and Windows on each version tag,
  with SHA-256 checksums; `irq --version`; license files (MIT OR Apache-2.0).
- **Benchmark:** 100 tasks and 755 edge-case tests (was 35 and 260), with independent
  reference solutions in IRQ, Python and Rust that all pass 755/755. The Rust harness
  now escapes control characters in strings.
- **Testing:** random whole programs (locals, loops, lists, maps, `opt`, `dec`, structs,
  enums, fallible calls) are checked and run in both the interpreter and the compiled
  backend, which must agree.
- **Diagnostics:** a type error points at the expression that caused it (the wrong
  argument, the unknown name or call) instead of the whole statement, in `irq check`
  JSON spans and in editors. The parser records a span for every expression node.
- **Error messages:** `return err(Name, "message")` attaches a message (any `str`) to an
  error, and `error_message(e)` reads it in an `err(e)` arm. `try` and a re-raised
  `err(e)` keep it, `irq run` prints `"message"` next to `"error"`, and web error
  responses include it.
- **Constants:** `const NAME: Type = literal` and `pub const` at the top level, used by
  name or as `module.NAME` from a module that `use`s it. A constant is a function of
  the module, so the checker, both backends and project interfaces handle it unchanged.
- **Formatter:** a comment right above a top-level item stays with it (the blank line goes
  before the comment), and constants may stand on consecutive lines. A test now keeps
  every example and benchmark reference in `irq fmt` form.

- **Editors:** `irq lsp` checks a project file with the project's other modules, so
  `use` resolves; definition and hover reach the other files, and a change re-checks
  the open files that use it.

- **Field names:** a struct or variant field may be named with a reserved word (`body`,
  `match`, `for`), so JSON names fit; variables and functions still may not.
- **Command-line arguments:** `irq run` and `irq interpret` take lists, structs, enums,
  maps and `opt` as JSON, read like `decode_json`.
- **Fix:** `irq interpret` wrote control characters in its JSON output as `\u{1}`, which is
  not JSON; it now uses the same encoder as `encode_json` (`\u0001`).

- **Exact decimals:** the `dec` type for money and rates: literals like `19.99`, exact
  `+` `-` and comparisons, `*` `/` rounded half to even at 6 places, `Overflow` and
  `DivisionByZero` traps. `to_dec`, `int_part`, `parse_dec`, `round_dec`, `format_dec`,
  `to_str`, `abs`, `min`, `max`. One runtime file serves the interpreter and compiled
  code. In JSON a `dec` is a number read exactly; in irq-web it can be a form, query or
  path value and a `TEXT` column. `tests.http.toml` accepts decimal numbers.

- **Matching an error:** the `e` of `err(e)` can be matched by name (`match e:` with one
  arm per error, in the callee's order), compiled and interpreted alike.

- **Times:** `format_time(ms, pattern)`, `parse_time(text, pattern)` (fails with
  `InvalidTime` unless the text matches and names a real date) and `weekday(ms)`, on
  `i64` milliseconds since 1970 UTC. One file serves the interpreter and compiled code;
  every day from year 1 to 9999 is checked to read back as written.

- **Text, order and numbers:** `contains`, `starts_with`, `ends_with`, `index_of` (a
  character position, `opt<u64>`), `replace`, `trim`, `upper`, `lower` and `join`; `<`
  `<=` `>` `>=` on strings (by character code); `sort` and `reverse` for lists; `min`,
  `max`, and `abs` (`Overflow` only for the smallest value). A literal argument takes its
  type from the context (`let xs: list<i64> = sort([3, 1])`, `min(4, n)`). The names are
  now built-ins, so a function of the same name must be renamed (the project example's
  `abs` became `magnitude`).

- **Fix:** compiled code moved an `opt`, `map` or enum variable into a `match`, so using
  the variable after the `match` did not compile (`irq web build` of a site that matched
  on an optional form field). Such variables are now cloned like strings and lists.
- **Example:** `examples/web/irq-site`, the IRQ company website: Arabic pages, a contact
  form that saves and mails messages, an admin area, and a daily digest job.

- **Mail:** `send_mail(mail, to, subject, text)` with the `Mail` capability. One plain
  address per call, no header can be injected, and mail is written to the outbox only
  when the request succeeds. A sender thread delivers the outbox by SMTP over TLS
  (`[mail] smtp`, user and password from environment variables named in irq.toml), with
  retries and `sent/`/`failed/` folders; without `smtp`, mail stays in the outbox.
  `tests.http.toml` checks mail with `expect.mails`; `irq web audit` lists routes that
  send mail.
- **Jobs:** `[jobs.<name>] run = "feature.function" every = "1h"` runs a service function
  on a schedule, in one transaction, never overlapping itself, in both servers.
  `irq web job <app> <name>` runs one once; a test case runs one with `job = "name"`.
  `examples/web/photos` mails on upload and sends a daily report.

- **File uploads and downloads:** a `Payload` field of type `Upload` takes a file from a
  `multipart/form-data` form; `save_upload`, `download`, `delete_upload` and
  `upload_name`/`upload_type`/`upload_size` work with the `Uploads` capability. A file's
  type is read from its content and must be one `[uploads] types` allows; a handle
  cannot be typed in; saves and deletes take effect only when the request succeeds;
  `[uploads] max_bytes` caps a form; `Download` answers with the file's type,
  `nosniff` and a sandbox policy. Both servers take `--uploads DIR`. `tests.http.toml`
  cases send files with `files`. OpenAPI describes multipart bodies and binary answers;
  `irq web audit` lists routes that take files. Example: `examples/web/photos`.

- **Static files, stylesheets and scripts:** an app's `static/` folder is served at
  `/static/...` with a fixed type per extension, an `ETag` and `304`, and is carried inside
  a built server. `stylesheet("/static/x.css")` and `script("/static/x.js")` add them to a
  page: the path is a literal and the file must exist. A page's policy allows its own
  styles, scripts, fonts and API calls; inline code still cannot run. `irq web new` starts
  with `static/site.css`, and `examples/web/tasks` has a stylesheet.

- **Framework benchmark (W5), `bench/web/`:** ten reference apps (tasks, blog, shop,
  bookings, library, polls, expenses, notes, links, guestbook) specified in text, with
  446 hidden HTTP cases each (134 of them security cases, tagged S1–S12). Reference
  solutions in irq-web (dev and built), FastAPI and Express all pass. `selftest.py`
  plants 13 known bugs that the cases must catch and 4 IRQ equivalents that
  `irq web check` must refuse. `generate.py` has a model write every app in all three
  frameworks with the same start-up repair loop, and reports correctness and
  vulnerabilities. The model comparison itself has not been run yet: it needs an API
  key.

- **`irq web dev --db FILE`:** the interpreter server keeps its SQLite data in `FILE`,
  as a built server's `--db` does, instead of `<app>/data/<app>.db`.

- **Fix:** a struct of another module inside `opt<...>` or `map<..., ...>` (for example
  `opt<accounts.Account>` returned by `accounts.by_email`) kept its unqualified name,
  so the caller's correct type annotation was refused. Only `list<...>` was handled.

- **`db: fresh` tests:** a `test` in an irq-web app can start with `db: fresh` to get
  `db: Db`, a new database with every migration (a temporary SQLite file, or a new
  PostgreSQL schema), removed afterwards. `irq web test` runs it; plain `irq test` fails it
  with a clear reason. `examples/web/tasks` tests that an owner reaches only their tasks.

- **HTML pages (W6):**
  - **`Html` type:** built only by `text` (escapes), `element`, `fragment`, `page` and
    `trusted_html` (audited). Elements and attributes come from fixed safe lists, written
    as literals. `href`/`src`/`action` values with unsafe schemes become `#`. `Html`
    cannot be a struct or enum field or come from `decode_json`. One shared builder
    (`html_runtime.rs`) serves the interpreter and compiled code.
  - **Responses:** a page is `text/html` with a strict CSP.
  - **Forms:** `application/x-www-form-urlencoded` payloads, with strict rules, for a
    `Payload` of scalars.
  - **`Redirect`:** `redirect`, `sign_in` and `sign_out` answer `303` to local paths
    only.
  - **Cookie sessions:** `irq_session`, `HttpOnly; Secure; SameSite=Strict`, alongside
    bearer tokens. A state-changing request counts the cookie only from the same origin
    (CSRF).
  - **Tooling:** OpenAPI describes pages, redirects and form bodies.
  - **Example:** `examples/web/tasks` has a sign-in page, a task list with forms, and
    sign-out. It has 52 HTTP cases, and a test shows XSS escaped and CSRF refused on both
    servers.
- **PostgreSQL (W3.3):** `[database] engine = "postgres"`, with `url_secret` naming the
  environment variable that holds the URL.
  - **Runtime:** one shared runtime (`db_runtime.rs`) runs both engines. On PostgreSQL
    it numbers `?` placeholders, gets `insert` ids with `RETURNING`, and sends each
    value as the type the server expects.
  - **Connections:** pooled, with TLS through rustls when the server offers it.
  - **Migrations:** a portable subset, translated for PostgreSQL. SQLite-only words are
    refused. Static checks still run on SQLite.
  - **Tests:** `irq web test` uses a fresh schema per file.
  - **Builds:** the server's cargo feature `postgres` compiles the client only when an
    app needs it.
  - **CI:** a PostgreSQL 16 job runs the tasks app's cases and compares `dev` with the
    built server.
- **LSP for irq-web apps (W4.3):** files under `app/` are checked as part of the whole app,
  with unsaved buffers through `irq_web::load_with`. Hover on a route method shows its
  map entry. Hover and go to definition work across features. Formatting works on feature
  files (`irq_parser::format_unit`).
- **Outgoing HTTP (W4.2d, language item L8):**
  - **In the language:** the `Http` capability, the `net` effect resource, and
    `http_get` / `http_post`, which return the reply body or fail with `HttpError`.
  - **Hosts:** only those in `[http] allow`, exactly, checked on every request (SSRF), and
    statically for URLs that start with a literal.
  - **Rules:** HTTPS (plain HTTP only for localhost), no redirects, 10 s and 1 MiB
    limits, and the host-only log.
  - **Audit:** `irq web audit` lists calls out. The client is ureq with rustls.
- **Server settings (W4.2c):**
  - **Limits:** `[web] max_body_bytes`, `timeout_ms` and `max_connections`, with safe
    defaults and bounds.
  - **CORS:** closed by default. `cors` lists exact origins, and preflights are answered
    from the route table.
  - **Headers:** every response adds `Content-Security-Policy`, `X-Frame-Options` and
    `Referrer-Policy`.
  - **Audit:** raised limits and CORS origins appear in `irq web audit`.
- **Secrets:** the `Secrets` capability, the `secrets` effect resource, and
  `read_secret(secrets, "NAME") -> opt<str>`. Values come from the environment.
  - **Names:** `[secrets] names` in `irq.toml` lists them, and `irq web check` requires
    every name to be a listed literal.
  - **Startup:** servers warn about missing secrets, by name only.
  - **Audit:** `irq web audit` lists the routes that read secrets.
- **`irq web audit [--markdown]`:** lists what a person should review, with file and
  line: `UPDATE`/`DELETE` without `WHERE`, public routes that write or start sessions,
  and rows chosen by the URL with one condition (IDOR, heuristic).
- **`irq web openapi`:** an OpenAPI 3.1 document from routes, types, `status` and
  `auth:`. Both examples pass `openapi-spec-validator`.
- **Auth (W4.1):** who may call each route.
  - **`auth:` on every route** (`none`, `user` or `role(name)`), as the first section. A
    route without it does not compile. Elsewhere it is an error.
  - **`user: CurrentUser`:** a capability only the framework makes, read with `user_id`
    and `has_role`.
  - **Sessions:** bearer tokens from `start_session(db, id, roles)` and `end_session(user)`.
    Each token is 32 random bytes, and only its SHA-256 is stored, in `irq_sessions`.
  - **Passwords:** `hash_password` and `verify_password` (Argon2id).
  - **Enforcement:** 401/403 come before any input is read, identically in `dev`, tests
    and built servers.
  - **Routing:** literal segments now win over parameters.
  - **HTTP cases:** `save = { name = "field" }` and `request.token = "{name}"`.
  - **Tools:** `map` and `explain` show `auth` and its responses. `add route` writes
    `auth: user` by default.
  - **Example:** `examples/web/tasks` now has accounts, per-user tasks and an admin route.
    It has 38 cases with full coverage, and the built server is compared byte for byte.
- **Database (W3.2, language item L7):** SQLite for irq-web apps.
  - **In the language:** the `Db` capability, the `db` effect resource, and the
    built-ins `query`, `query_one`, `query_opt`, `execute` and `insert`. A query's row
    type comes from the context, like `decode_json`. SQL must be a string literal, and
    the values are a list of `?` arguments written in place, so SQL injection does not
    compile. A row is a struct matched by column names, or one column. Typed IDs map
    to columns.
  - **Migrations and checks:** migrations live in `db/migrations/NNNN_<feature>_<what>.sql`.
    `irq web check` prepares every SQL literal against the schema the migrations build,
    catching columns, `?` count, reads versus writes, row fields and column types.
    Table ownership comes from SQLite's authorizer.
  - **Transactions:** one per request. `ok` commits; `err` and traps roll back.
  - **One shared runtime:** `db_runtime.rs` is pasted into built servers and compiled
    into irq-web. The interpreter reaches it through the new `irq_interp::DbHost` trait.
  - **Builds:** an app with a database builds with cargo against a lock file that ships
    with `irq`. `irq build`/`run` refuse a single module that takes `Db`.
  - **Example:** `examples/web/tasks`, with CRUD, a transactional bulk route and full HTTP
    coverage. Tests compare `dev` and the built server byte for byte.
- **Tests in the language (L9):** `test "name"` with a `body:` can call `assert(bool)`.
  Only tests may call `assert`. Tests are checked with the module, never built, and run by
  `irq test file.irq`, which prints JSON with a reason for each failure. The formatter,
  EBNF and GBNF know them. The parser now rejects `( )` with a space.
- **`irq web test <app> [--cover]`:** runs each feature's IRQ tests and its
  `tests.http.toml` cases. The cases are strict TOML data, sent in-process through the
  servers' URL and route code, with partial body matching and field-named failures.
  `--cover` lists routes and declared errors no case reaches. `new` and `add feature`
  write a first case, and the shop example is fully covered.
- **irq-web W2.2.**
  - **`app/shared/`:** pure types and rules any feature can use. Every `model.irq` is pure
    too, and no feature can use `root`.
  - **`irq web dev`:** serves the app with the interpreter and reloads when files change.
    The HTTP layer is one shared Rust file (`http_runtime.rs`), and tests compare `dev`
    and `build` responses byte for byte.
  - **`irq web map [feature]` and `irq web explain METHOD URL`:** interfaces, routes,
    calls, effects and every response. Error statuses are computed by the feature's
    `status` function.
  - **`irq web new` and `irq web add feature|route`:** templates that pass `check`, and
    nothing is overwritten.
  - **Field paths:** a 400 for a bad body names the field, such as `items[1].quantity`.
- The interpreter runs several modules together (`irq_interp::call_in`), resolving
  qualified calls, types and JSON decoding.
- `irq_hir::callees` lists the functions a function calls.
- **irq-web, first server** (framework phase W2.1). Commands: `irq web check`, `routes`,
  `build` and `serve`.
  - **Features:** an app is `app/<feature>/` folders, and each feature is one namespace
    built from `model`, `service`, `errors` and `routes/`.
  - **Routes:** the URL is the file path and the function name is the method.
  - **Inputs:** `Path`, `Query` and `Payload` are typed and checked strictly.
  - **Responses:** JSON. Each error's status comes from an exhaustive
    `status(error: Error)`, and a trap becomes `500` with a trace id.
  - **Server:** a hardened std-only HTTP/1.1 server (limits, timeouts, connection cap).
  - **Example and docs:** `examples/web/shop` and `docs/web.md`.
  - Files without a `mod` line are parsed with `irq_parser::parse_unit`.
- **Command-line programs** (framework phase W1).
  - New capabilities `Stdout`, `Stderr`, `Stdin`, `Env` and `Clock`, with `print`,
    `read_line`, `read_all`, `env_var` and `now_ms`.
  - Effects are now resource lists: `reads: clock, env, fs, io` and `writes: fs, io`,
    checked through every call.
  - `pub fn main(..., args: list<str>)` is a program. `irq build --bin` compiles it into a
    native executable with clean output, errors on stderr and exit codes 0, 1 and 3.
  - `irq run` and `irq interpret` grant capabilities, pass a trailing `list<str>` the
    remaining arguments, and now pass stdin and stderr through.
  - Examples: `examples/cli/{wc,greet,tally}.irq`, built and run by the test suite.
  - **Breaking:** `print`, `read_line`, `read_all`, `env_var` and `now_ms` are built-in
    names, and the capability names cannot name a struct or enum.
- **Language: JSON** (W0-L5). `encode_json(v)` writes any storable value. `decode_json(text)`
  reads the type its context gives (`let x: T = try decode_json(text)`) and fails with
  `InvalidData`. Decoding is strict:
  - integers only, within the target type;
  - no unknown or duplicate keys;
  - missing fields only for `opt`;
  - canonical integer map keys.

  The Rust backend and the interpreter implement the same rules. A 28-case corpus checks
  that they agree. `put`/`lookup`… and now `encode_json`/`decode_json` are built-in names.
- **Language: `map<K, V>`** (W0-L2). A map is always ordered by key; keys are `str` or an
  integer type. Literals are `{}` and `{"a": 1}`, and a literal may not repeat a key.
  - Reading: `lookup(m, k)` returns `opt<V>`, so a missing key cannot be ignored.
  - Updating: `put` and `remove`, done in place for `m = put(m, ...)`.
  - Querying: `has`, `keys`, `values` (both in key order) and `len`.
  - `irq run` prints maps as JSON objects in key order.
  - Clearer messages for `m[k]`, `xs[i]`, `&&` and `||`.
  - **Breaking:** `put`, `remove`, `lookup`, `has`, `keys` and `values` are now built-in and
    cannot be function names. The guide's "map from a list of structs" recipe now uses
    `map`.
- **Language: `opt<T>`** (W0-L3). A value that may be missing is `some(v)` or `none`; there is
  no null. It cannot be used as a `T`: it is read only through `match` with `some(v):` then
  `none:`. `none` takes its type from context. Optionals work in fields, in lists and with
  `==`. `irq run` prints `null` for `none`. `some` is now a reserved word.
- **Language: `enum`** (framework phase W0-L1). Variants with or without named fields,
  built as `Pending` or `Paid(amount: 5, receipt: "R")`. An exhaustive `match` has one arm
  per variant in declaration order, and no catch-all `_`. `Variant(p):` binds the fields as
  `p.field`. Enums also support:
  - equality;
  - use in lists and structs;
  - `pub enum` across modules, with `m.Variant`;
  - JSON output (`"V"` or `{"V":{...}}`).

  Supported by the checker, interpreter, Rust backend, formatter, GBNF grammar and docs.
  `irq verify` reports `unknown` for enum code. See `docs/spec.md` §13 and
  `docs/guide.md` §14.
- Documentation: a complete language guide for programmers and AI models
  (`docs/guide.md`), a rewritten English `README.md` and an Arabic `README.ar.md`.
  Every complete IRQ program in them is compiled by the test suite.
- `irq check` / `irq check-project` report the checks that really run (effects,
  capabilities, bounds proofs, control flow); the old output listed effects, `for`
  and `break` as unchecked.

## 0.8.0 — 2026-11-27

- `irq verify`: SMT-based contract verification (proven / refuted with a
  replayable counterexample / unknown).
- Reference interpreter (`irq interpret`) and backend differential testing.
- `irq fmt` canonical formatter that keeps comments; `irq lsp` language server.
- `#![forbid(unsafe_code)]` in every crate; `SECURITY.md`.
- Consolidated specification, compatibility policy and 1.0 checklist.
- Security: `Dir` paths reject `:`, which on Windows let `C:/...` replace the
  granted root; Windows device names and trailing `.`/space are rejected there.
  CI now runs on Linux, macOS and Windows.

## 0.7.0 — 2026-11-26

- File IO through the host-granted `Dir` capability; `reads: fs` / `writes: fs`
  enforced across calls; symlinks and escaping paths refused; run time limit.
- Call statements for `()`-valued calls. Threat model.

## 0.6.0 — 2026-11-26

- Modules: `use`, qualified names, `pub struct`, privacy, import-cycle detection,
  `check-project` / `run-project` / `emit-rust-project`.
- Token-based parser with error recovery and statement spans.

## 0.5.0 — 2026-11-25

- `struct`, `continue`, nested lists, bounds proofs for `while i < len(xs)`.
- GBNF grammar for constrained decoding; machine-applicable `fixes` and `irq fix`.

## 0.4.0 — 2026-11-24

- `list<T>`, `for`, list and string built-ins, `+` on strings.

## 0.3.0 — 2026-11-24

- `else if`, optional `else`, `break`, explicit integer conversions,
  statement-level diagnostics.

## 0.2.0 — 2026-11-23

- Explicit results (`T | err(...)`, `ok`, `err`, `try`, `match`), runtime
  contracts, trap model with `checked_*`, optional signature sections,
  HIR-based backend, `irq run`, `irq prompt`, LLM benchmark harness.

## 0.1.0 — 2026-11-21

- First executable subset: scalar types, `let`, `if/else`, `while`, checked
  arithmetic, JSON diagnostics, Rust backend.
