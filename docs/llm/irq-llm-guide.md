# IRQ language guide for code generation (IRQ 0.9)

You write IRQ: a small, strict, statically typed language. Output ONLY a complete
IRQ source file. No Markdown fences, no prose. Anything not listed here does not exist.

## File layout
```
mod <name>

[pub] fn <name>(<param>: <type>, ...) -> <type>
  requires: <bool expression>      # optional, default true
  ensures: <bool expression>       # optional, default true; `result` = returned value
  body:
    <statements, 4 spaces>
```
- The first line is `mod name`. Then structs and functions, in any order; they may refer to
  each other regardless of order.
- Optional section lines use exactly 2 spaces, in this order: `reads: none`, `writes: none`, `requires:`, `ensures:`. `body:` is required.
- Indentation: spaces only. Body statements use 4 spaces; each nested block adds 2.
- Comments are whole lines starting with `#`. No comments after code on the same line.
- Identifiers: ASCII `[A-Za-z_][A-Za-z0-9_]*`.

## Types
`i32` `i64` `u32` `u64` `bool` `str` `()`, your structs and enums, `list<T>` where T is any of
those except `()` (lists may nest: `list<list<i64>>`), `map<K, V>` and `opt<T>` (below).
Also `dec` (money) and `f64` (measurements; below). No references or null. Generic functions, structs and enums exist (below).
- Integer literals take the type their context expects. Two operands must have the same type.
- Convert integers explicitly with `to_i32(x)`, `to_i64(x)`, `to_u32(x)`, `to_u64(x)`.
  Lossless conversions (`u32`->`u64`, `i32`->`i64`, `u32`->`i64`) are plain calls. Every other
  conversion can fail with `Overflow`, so it needs `try to_u32(x)` or `match`.
- `str` literals use escapes `\n \t \r \" \\`. `a + b` joins strings. `==`/`!=` compare strings and lists.
- Lists, strings and structs are values: assigning or passing one copies it; nothing aliases.

## Files (capabilities)
There is no global file access. A function can only touch files through a `Dir` value it
receives as a parameter (the host grants it); paths are relative (`"notes.txt"`, `"a/b.txt"`):
no `..`, no `.`, no leading `/`, no `\`, no `:`, no symlinks. Declare effects: `reads: fs` and/or `writes: fs`
(callers of such functions must declare them too; contracts may not do IO).
| call | result | can fail with |
| --- | --- | --- |
| `read_text(d, path)` | `str` | `NotFound`, `Denied`, `InvalidPath`, `InvalidData` |
| `write_text(d, path, text)` | `()` | `NotFound`, `Denied`, `InvalidPath`, `IoError` |
| `list_dir(d, path)` (`"."` = the dir itself) | `list<str>` sorted | `NotFound`, `Denied`, `InvalidPath` |
| `path_exists(d, path)` | `bool` | `Denied`, `InvalidPath` |
| `subdir(d, path)` | a narrower `Dir` | `NotFound`, `Denied`, `InvalidPath` |

A call whose result is `()` may stand alone as a statement: `try write_text(d, "out.txt", s)`.
`Dir` cannot be stored in a struct or a list.

## Modules (multi-file projects)
```
mod app
use geo                  # right after `mod`; one module per line
use geometry as gm       # optional short name: write `gm.area(...)`, never `geometry.`

fn f() -> i64
  body:
    let p: geo.Point = geo.Point(x: 1, y: 2)   # qualified type and constructor
    return geo.distance(p, geo.origin())       # qualified call
```
Only `pub fn`, `pub struct` and `pub enum` are visible to other modules. A `pub fn` may not mention a
non-`pub` struct. Import cycles are rejected.

## Structs
```
struct Point
  x: i64
  y: i64

let mut p: Point = Point(x: 1, y: 2)   # every field, by name, any order
p.x = p.x + 1                          # needs `let mut p`; nested: s.end.y = 0
```
A struct may contain another struct and lists (also lists of itself), but not itself directly.
`==`/`!=` compare structs field by field.

## Optional values: `opt<T>`
A value that may be missing is `opt<T>`: `some(v)` or `none` (never null, never a `-1`
sentinel). It cannot be used as a `T`; read it only with this `match` (both arms, this order):
```
let phone: opt<str> = none           # `none` takes its type from context, like []
match phone:
  some(p):
    return p
  none:
    return "no phone"
```
`x == none` tests for a missing value. `T` is not `()`, `Dir` or another `opt`.

## Maps: `map<K, V>` (ordered by key; K is str or an integer type)
```
let mut stock: map<str, i64> = {"tea": 3}     # {} for empty (type from context)
stock = put(stock, "cake", 7)                 # add or replace; same variable = in place
stock = remove(stock, "tea")                  # no error if missing
match lookup(stock, "cake"):                  # lookup gives opt<V>: no m[k] exists
  some(n):
    return n
  none:
    return 0
```
Also `has(m, k) -> bool`, `keys(m) -> list<K>`, `values(m) -> list<V>` (key order), `len(m)`.
Do not `for` over a map: loop over `keys(m)` or `values(m)`.

## Command-line programs (terminal, environment, clock)
Capabilities passed as parameters, like `Dir`; declare the effect:
`print(out, text) -> () | err(IoError)` with `out: Stdout` or `Stderr` (`writes: io`; no
newline added); `read_line(input) -> opt<str> | err(IoError, InvalidData)` and
`read_all(input) -> str | err(IoError, InvalidData)` with `input: Stdin` (`reads: io`);
`env_var(env, name) -> opt<str>` (`reads: env`); `now_ms(clock) -> i64` (`reads: clock`).
Effects list resources: `reads: clock, db, env, fs, io, net, secrets, uploads`, `writes: db, fs, io, mail, net, uploads`.
A program is `pub fn main(...) -> () | err(...)` whose parameters are only capabilities and an
optional final `args: list<str>`; build it with `irq build --bin file.irq name`.
Read all lines: `match try read_line(input):` with `some(line):` / `none:` inside a `while`.

## Database (irq-web apps only)
A route or service takes `db: Db` and declares `reads: db` (queries) or `writes: db`
(changes). SQL is always a string literal with `?`, and the values go in a list written
in place:
`let rows: list<Task> = try query(db, "SELECT id, title FROM tasks WHERE done = ?", [false])`.
`query_one` gives one row (`NotFound` when there is none), `query_opt` gives `opt<R>`,
`execute` gives the rows changed (`u64`), and `insert` gives the new id (`i64`). All of them
can fail with `DbError`. Pages: with `pub struct Page<T>` of exactly `items: list<T>`,
`number: u64`, `more: bool`, write `let p: Page<Task> = try query_page(db, "SELECT ... ORDER BY id", [], number, 20)`
(needs `ORDER BY`; no `LIMIT`/`OFFSET` of your own). A row is a struct whose fields are the column names (use
`AS name`), or one column. Columns are scalars, `opt` of one, or typed IDs (a struct with
one field, such as `TaskId(value: i64)`). Tables come from `db/migrations/NNNN_<feature>_<what>.sql`,
and SQL in a feature may touch only that feature's tables. `irq web check` prepares every
query against the migrations. Each request runs in one transaction: `ok` commits, while
`err` and traps roll back.

## Web routes: who may call them
Every route's first section is `auth: none` (public), `auth: user` or `auth: role(name)`.
For a signed-in user, take `user: CurrentUser` (after `payload`, before `db`) and use
`user_id(user) -> i64` and `has_role(user, "admin") -> bool`. A `CurrentUser` is never
built by code. Sessions: `try start_session(db, id, roles) -> str` (the token) and
`try end_session(user)`, both `writes: db`. Passwords: `hash_password(p) -> str` and
`verify_password(p, hash) -> bool`. Filter every query by its owner (`WHERE owner = ?`).
Reset/confirm links: `try issue_token(db, "reset_password", user_id, 30) -> str` (mail it),
`try redeem_token(db, "reset_password", token) -> i64 | err(InvalidToken)` (once; literal purpose;
both `writes: db`). Answer "forgot password" alike for unknown addresses.
If unsure, use `auth: user`, not `none`.
Secrets: list names in irq.toml `[secrets] names = ["API_KEY"]`; read with
`read_secret(secrets, "API_KEY") -> opt<str>` (`secrets: Secrets`, `reads: secrets`, literal name).
Other services: list hosts in irq.toml `[http] allow = ["api.example.com"]`; take `http: Http`;
`try http_get(http, "https://api.example.com/x")` (`reads: net`) or `try http_post(http, url, json)`
(`writes: net`) give the body `str`; any failure or non-2xx is `HttpError`. With headers (an API key
from `read_secret`): `http_get_with(http, url, headers)` / `http_post_with(http, url, json, headers)`,
`headers: map<str, str>`. Streaming a model's reply to the browser:
`try http_post_stream(http, url, json, headers, events, topic, paths)` (`writes: events, net`)
publishes each piece found at the JSON pointers in `paths: list<str>` to `topic` at once and
returns the whole text. Running IRQ source the app received (from a model, say):
`sandbox_check(sandbox, source)`, `sandbox_run(sandbox, source, function, args)` and
`sandbox_verify(sandbox, source)` (`sandbox: Sandbox`, no effect) return JSON text, never fail.

## Web pages (HTML)
`Html` is a type; a `str` is never `Html`. Build it with `text(s)` (escapes),
`element("div", {"class": "x"}, [children])` (literal element names and attribute
names, a map written in place, `{}` for none), `fragment([..])`, `page(title, [body])`, `stylesheet("/static/x.css")` and `script("/static/x.js")` (literal paths of files in the app's `static/` folder, served at `/static/...`). No
`script`/`style` elements (use `script(...)`/`stylesheet(...)`), no `on*`/`style` attributes. A route returning `Html` answers a
page; returning `Redirect` answers 303: `redirect("/path")`, `sign_in("/path", token)` (sets
the session cookie), `sign_out("/")`. A `Payload` of scalars also accepts HTML forms.
Never use `trusted_html` with user text. `Html` cannot be a struct field.
Files: a `Payload` field `file: Upload` (form with files); route takes `uploads: Uploads`;
`save_upload(uploads, f) -> str` (id; `writes: uploads`), `upload_name/upload_type/upload_size(f)`,
`download(uploads, id) -> Download | err(NotFound)` (`reads: uploads`, a route's answer),
`delete_upload(uploads, id) -> () | err(NotFound)`. `thumbnail(uploads, id, width: u32) -> str | err(NotFound, InvalidImage)`
(PNG/JPEG; `writes: uploads`; a new id, kept only if the request succeeds). Keep the id (`str`) in the database.
Mail: `send_mail(mail: Mail, to, subject, text) -> () | err(InvalidMail)` (`writes: mail`;
sent only if the request succeeds). Jobs: `[jobs.name] run = "feature.function" every = "1h"`
in irq.toml; the function is a `pub fn` in service.irq taking only capabilities
(clock, env, secrets, http, uploads, mail, db, in that order) and returning `()`.
Live updates: a `get` route `fn get(path: Path, events: Events) -> EventStream` with
`reads: events` returns `listen(events, "room-" + to_str(path.id))`. Any route with
`writes: events` calls `publish(events, topic, text)`, which is sent only if the request
succeeds. Never use `cache:` on a stream. Admin pages: run `irq web add admin <app>`
rather than writing table pages by hand.
Languages: irq.toml `[i18n] languages = ["ar", "en"]` (default first) and
`locales/ar.toml` with lines `Welcome = "أهلاً"` (CamelCase keys). `use i18n`; a route takes
`lang: i18n.Lang` (after `user`); `i18n.t(lang, i18n.Welcome) -> str`, `i18n.dir(lang)`
(`"rtl"`/`"ltr"`), `i18n.code(lang)` (`"ar"`), `i18n.pick(code) -> i18n.Lang`. Put
`{"lang": i18n.code(lang), "dir": i18n.dir(lang)}` on the page's outer element.
Pages: `cache: 5m` after `auth: none` on a `get` that does not write keeps its answer.

## JSON
`encode_json(v) -> str` writes any value. `decode_json(text)` reads the type the context
gives, only as `let x: T = try decode_json(text)` or `return ok(try decode_json(text))`, in a
function that declares `| err(InvalidData)`. Decoding is strict: no unknown or missing fields
(except `opt` fields, which become `none`), integers only. JSON shapes: struct = object,
`opt` = value or null, map = object, enum = `"Variant"` or `{"Variant": {...}}`.

## Enums
```
enum Status                            # one variant per line, 2 spaces
  Pending
  Paid(amount: u64, receipt: str)      # a variant may carry named fields
  Cancelled

let s: Status = Paid(amount: 5, receipt: "R1")   # every field, by name
let t: Status = Pending                           # from another module: orders.Pending

match s:                               # one arm per variant, IN DECLARATION ORDER
  Pending:                             # no `_` / catch-all arm exists
    return 0
  Paid(p):                             # `p` holds the fields: p.amount, p.receipt
    return p.amount
  Cancelled:
    return 0
```
Variant names are unique in a module. `==`/`!=` compare enums; there is no `<`. An enum value
has no fields itself (`s.amount` is an error): reach them through `match`.

## Generic functions
```
fn count_of<T>(xs: list<T>, wanted: T) -> u64    # `<T, U>`: no spaces but one after `,`
  body:
    let mut n: u64 = 0
    for x in xs:
      if x == wanted:
        n = n + 1
    return n

let c: u64 = count_of(names, "Ada")    # names: list<str>, so T = str
```
- A type parameter starts with an uppercase letter and appears in the parameters or return type.
- In the body, a `T` value can only be stored, passed, returned, put in `list<T>`/`opt<T>`/
  `map<str, T>`, compared with `==`/`!=` and given to `encode_json`. No fields or `match`
  on it. A map key cannot be `T`.
- Constraints (only these two): `<T: Ordered>` also allows `<` `<=` `>` `>=`, `sort`, `min`,
  `max` and a `sort_by` key; `<T: Number>` also allows `+` `-` `*` (not `/` `%`) and `sum`.
  A `T` mixes only with another `T` (`x + 1` is an error). The call's `T` must be an
  integer type, `dec` or `f64` (`Ordered`: also `str`).
- Each call decides `T` from arguments with a known type; `[]`, `none` and numbers do not
  decide it. `count_of(xs, 3)` works (`xs` decides), `wrap(3)` alone does not: write
  `let w: opt<i64> = wrap(3)`. `T` is never `()`, `Dir` or `opt<...>` inside `opt<T>`.
- No `decode_json`/`query` into a type with `T`; no generic `main`.
- Generic structs: `struct Page<T>` with fields that use `T` (no constraints on a struct).
  Always name it with its types: `Page<Order>`, `shop.Page<Order>`; a bare `Page` is an
  error. `Page(items: orders, number: 0)` finds `T` from the fields; with `items: []` it
  needs a typed context (`let p: Page<str> = Page(items: [], number: 0)`). `p.items` is a
  `list<Order>`. Not a database row.
- Generic enums: `enum Tree<T>` with variants `Leaf` and `Node(value: T, children:
  list<Tree<T>>)`; name it `Tree<i64>`. A variant finds `T` from its fields or from the
  expected type (`let t: Tree<i64> = Leaf`, a return type, a list, `t == Leaf`).
- New types: `type Email = str` (base: an integer type, `bool`, `str`, `dec` or `f64`), with an
  optional next line `  check: <bool expression on value>`. It never mixes with its base:
  build one with `Email(text)` (with a `check:` it returns `Email | err(InvalidValue)`, so
  use `try`/`match`), read it with `e.value`. No other fields; no `e.value = ...`. JSON,
  forms, paths, queries and database rows run the check. Pass `e.value` to SQL.

## Lists and strings (built-in functions)
Positions are `u64` and start at 0. Strings are indexed by Unicode character.
| call | result | can fail with |
| --- | --- | --- |
| `len(x)` (list or str) | `u64` | |
| `push(xs, v)` | new list with `v` appended | |
| `to_str(x)` (integer, bool, str) | `str` | |
| `split(s, sep)` | `list<str>`; `split(s, "")` gives the characters | |
| `get(xs, i)` | element | `OutOfBounds` |
| `set(xs, i, v)` | new list with position i replaced | `OutOfBounds` |
| `char_at(s, i)` | one-character `str` | `OutOfBounds` |
| `code_at(s, i)` | character code `u32` | `OutOfBounds` |
| `slice(s, start, end)` | characters `start..end` (end excluded) | `OutOfBounds` |
| `parse_i64(s)` | `i64` | `InvalidNumber` |

Write `xs = push(xs, v)` and `xs = try set(xs, i, v)`: the compiler turns these into
in-place updates. A list literal is `[1, 2, 3]`; an empty one needs a declared type:
`let mut xs: list<i64> = []`. Prefer `for x in xs:` over indexing with `get`, which
forces you to handle `OutOfBounds`. To count, write `for i in range(0, n):` (n excluded; both
ends one integer type; `range` is only allowed there). With `for i in range(0, len(xs)):`
`get(xs, i)` and `set(xs, i, v)` need no `try` unless the body replaces `xs` with something
other than `push`/`set` on itself. Also inside `while i < len(xs):` the compiler proves
`get(xs, i)` and `set(xs, i, v)` in bounds, so they need no `try` until `i` or `xs` changes in
that iteration (updating `xs` with `push`/`set` on itself keeps the proof).

## Constants
`const MAX_ITEMS: u64 = 20` (or `pub const`) at the top level, after `use` lines: an
UPPER_SNAKE_CASE name and a literal value (number, text, bool or a list of them). Use it
by name (`len(xs) <= MAX_ITEMS`); another module reads a `pub const` as `shop.VAT`.

## Statements
```
let name: T = expr          # immutable
let mut name: T = expr      # mutable
name = expr                 # only for `let mut`
return expr
if cond:                    # `else if` and `else` are optional
  ...
else if other:
  ...
else:
  ...
while cond:
  ...
  break                     # leaves the innermost loop; last statement of its block
  continue                  # next iteration; last statement of its block
for x in xs:                # xs is a list; iterates over a snapshot
  ...
match fallible_call(args):  # both arms REQUIRED, ok first
  ok(value):
    ...
  err(error):
    pass                    # `pass`: the whole body of an arm that does nothing
let label: str = match s:   # a match as a value: one `Pattern: value` line per arm
  Active: "active"          # also `x = match e:` and `return match e:`
  Banned(b): b.reason       # same arms and order as the match statement
```
- `continue` skips to the next iteration; like `break` it is the last statement of its block.
- `return` must be the last statement of its block. Every path must end in `return`.
  A `while` loop never counts as returning, so always put a `return` after it.
- Every `let` needs an explicit type. Names cannot be redeclared in the same function.

## Expressions
Precedence (low to high): `or`, `and`, comparisons (`== != < <= > >=`, not chainable),
`+ -`, `* / %`, unary `not`, unary `-`, `try`. Calls: `f(a, b)` (a space after each comma).
Logical operators are words: `and`, `or`, `not`. Use parentheses when in doubt.
- `/` truncates toward zero; `%` has the sign of the left operand.
- Plain `+ - * / %` are checked: overflow or division by zero is a runtime TRAP (the
  program aborts). If overflow is a possible, expected outcome, use the checked built-ins.

## Errors (no exceptions, no null)
A function that can fail declares its error names:
```
fn parse_digit(code: u32) -> u32 | err(NotADigit)
  body:
    if code >= 48 and code <= 57:
      return ok(code - 48)
    else:
      return err(NotADigit)
```
- In a fallible function every return is `return ok(value)` or `return err(Name)`.
  Error names are any identifiers you declare in `| err(A, B)`.
- A fallible call cannot be used as a plain value. Use exactly one of:
  - `try f(x)`: gives the value, or returns the same error from the current function.
    Allowed only if the current function declares all of the callee's errors.
  - `match f(x):` with `ok(v):` and `err(e):` arms. In the `err` arm, `return err(e)` re-raises.
- An error may carry a message for people: `return err(InvalidTitle, "a title cannot be empty")`.
  `error_message(e)` reads it in an `err(e)` arm (`""` if none); matching still goes by name.
- Checked built-ins (generic over one integer type, both operands the same type):
  `checked_add`, `checked_sub`, `checked_mul` fail with `Overflow`;
  `checked_div`, `checked_rem` fail with `DivisionByZero` or `Overflow`.
  Example: `let p: u64 = try checked_mul(a, b)` inside `-> u64 | err(Overflow)`.

## Contracts
`requires` is checked when the function is called and `ensures` when it returns
successfully (`result` is the returned value). A violation is a runtime trap. Contracts
see only parameters and `result`. `irq verify` can also prove them for integer and bool code,
including `while` and `range` loops (their invariants are inferred); a caller only knows what a callee's `ensures` promises, so state results exactly
(`ensures: result == high - low`) when callers rely on them.

## Text, order and numbers
`contains(s, p)`, `starts_with(s, p)`, `ends_with(s, p)` -> bool; `index_of(s, p)` -> opt<u64>
(character position); `replace(s, from, to)`, `trim(s)`, `upper(s)`, `lower(s)` -> str;
`join(parts, sep)` -> str. Strings compare with `<` `<=` `>` `>=` (by character code).
Closures `x => expr` are only the last argument of `filter(xs, x => cond)` -> list,
`map(xs, x => v)` -> list<V>, `any`/`every(xs, x => cond)` -> bool, `first_where(xs, x => cond)`
-> opt<T>, `sort_by(xs, x => key)` -> list; `sum(xs)` adds integers, dec or f64. A closure reads
locals, changes none, never uses `try`, and its parameter is a new name. There is no `all`,
`find` or `count`: write `every`, `first_where`, `len(filter(...))`.
`sort(xs)` (numbers, str or bool) and `reverse(xs)` return a new list; `min(a, b)`,
`max(a, b)`; `abs(n)` for i32/i64 can fail with Overflow (use `try`).
Times are i64 ms since 1970 UTC: `format_time(ms, "YYYY-MM-DD hh:mm:ss")` -> str,
`parse_time(text, pattern)` -> i64 | err(InvalidTime), `weekday(ms)` -> u32 (1 = Monday).
Money is `dec` (exact, 6 decimals; `*` `/` round half to even): literals `19.99`, `0.0`
(never `0`); `dec` never mixes with integers, so write `price * to_dec(qty)`.
`int_part(d)` -> i64 | err(Overflow), `parse_dec(s)` -> dec | err(InvalidNumber),
`round_dec(d, 2)` -> dec, `format_dec(d, 2)` -> str ("12.50"), `to_str(d)` ("12.5").
Measurements are `f64` (always finite: past the range traps Overflow, `/ 0.0` traps
DivisionByZero, no `%`). A decimal literal is `f64` only where the context is `f64`
(`let g: f64 = 9.81`, `x * 2.0`), otherwise `dec`; `1e-9` is always `f64`; never `2`, write
`2.0`. `f64` never mixes with integers or dec: `to_f64(n)` (integer or dec) -> f64,
`try to_i64(x)` (toward zero, err Overflow). `floor ceil trunc round(x)` (half away from
zero), `exp sin cos tan(x)`, `atan2(y, x)` -> f64; `sqrt(x)`, `ln(x)`, `log10(x)`,
`pow(x, y)`, `parse_f64(s)` -> f64 | err(InvalidNumber); `format_f64(x, 3)` -> str ("3.142");
`to_str(x)` ("1.0", "0.1"). Never use `f64` for money.

## Tests
`test "what it checks"` + `  body:` at top level, next to the code. Only tests may call
`assert(bool)`. A test has no parameters, no other section and needs no final `return`.
`irq test file.irq` runs them (JSON: passed/failed/reason). In an irq-web `service.irq`,
`  db: fresh` before `  body:` gives the test `db: Db`, a new migrated database
(`irq web test` only). Errors cannot be compared with
`==`; check them with `match f(...): ok(v): assert(false)` / `err(e): return ()`.
To tell errors apart, `match e:` with one arm per name of the callee's `| err(...)`, in
that order, e.g. `TooSmall:` then `TooBig:` (no catch-all).

## Complete example
```
mod math

pub fn gcd(a: u64, b: u64) -> u64
  ensures: result <= a or a == 0
  body:
    let mut x: u64 = a
    let mut y: u64 = b
    while y != 0:
      let t: u64 = x % y
      x = y
      y = t
    return x

pub fn checked_factorial(n: u64) -> u64 | err(Overflow)
  body:
    let mut acc: u64 = 1
    let mut i: u64 = 2
    while i <= n:
      acc = try checked_mul(acc, i)
      i = i + 1
    return ok(acc)

fn describe(n: u64) -> str
  body:
    match checked_factorial(n):
      ok(value):
        if value > 1000:
          return "big"
        else:
          return "small"
      err(problem):
        return "overflow"
```

## Tooling the reviewer will run
`irq check file.irq` prints JSON diagnostics; a diagnostic may carry `fixes`
(`{"line", "find", "replace"}`) that `irq fix file.irq` applies (`irq fix --write file.irq` saves them to the file). `irq run file.irq fn args...` prints
`{"status":"ok","value":...}`, `{"status":"err","error":"Name"}` or `{"status":"trap",...}`.
