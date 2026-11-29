# irq-web: building HTTP APIs in IRQ

> **Status:** phase W2 of [the framework study](framework/00-README.md).
> - **Works today:** features, `shared/`, routes from files, typed inputs, JSON, error
>   statuses, a native server, `dev` on the interpreter, and `new`, `add`, `map` and
>   `explain`.
> - **Also works:** `irq web test`, which runs IRQ tests and HTTP cases written as data,
>   and a SQLite database with checked SQL, migrations and one transaction per request.
> - **Not yet:** authentication, PostgreSQL and OpenAPI.

An app is a folder. Its structure *is* its routing: you never register a route.

```text
shop/
├── irq.toml                      [package] name = "shop"   [web] port = 8080
└── app/
    ├── products/                 a feature  ⇒  /products
    │   ├── model.irq             types and pure rules
    │   ├── service.irq           operations
    │   ├── errors.irq            error name → HTTP status
    │   └── routes/
    │       ├── index.irq         /products
    │       └── [id].irq          /products/:id
    ├── orders/  ...              uses products: `use products`
    ├── shared/model.irq          pure types and rules any feature may use
    └── root/routes/health.irq    /health   (`root` routes sit at "/")
```

The full examples are [`examples/web/shop`](../examples/web/shop) and
[`examples/web/tasks`](../examples/web/tasks), which uses a database.

## Commands

| Command | What it does |
| --- | --- |
| `irq web new <dir>` | A new app: `irq.toml`, `.gitignore` and a `/health` route |
| `irq web add feature <app> <name>` | A feature: `model.irq`, `service.irq` and `routes/index.irq` (`shared` gets only `model.irq`) |
| `irq web add route <app> <feature/path> [method]` | A route file, such as `orders/[id]/cancel post`, or one more method in an existing file |
| `irq web check <app>` | Check the whole app: framework rules and types; JSON diagnostics with file and line |
| `irq web map <app> [feature]` | The app as JSON: features, what they use, their public functions and types, and routes with real error statuses, effects and calls |
| `irq web explain <app> <METHOD> <url>` | What one request does: the file, inputs, path values, calls, and every possible response |
| `irq web routes <app>` | The route table as JSON: method, path, file, inputs, output, errors |
| `irq web test <app> [--cover]` | Run every feature's `test` blocks and `tests.http.toml` cases in the interpreter; `--cover` lists the routes and errors no case reaches |
| `irq web dev <app> [--port N]` | Serve the app with the interpreter, without `rustc`; reloads when a file changes |
| `irq web build <app> <out>` | Compile the app into one native server executable |
| `irq web serve <app> [--port N]` | Build and run it |

Every server listens on `127.0.0.1` at the port from `irq.toml`. Override it with
`--port N`, where `0` picks a free port, and `--host ADDRESS`. Its first stderr line is
`listening on http://...`, followed by one JSON log line per request.

The scaffolding commands never overwrite a file, and what they generate passes
`irq web check` as it is. Start an app with them, then edit:

```console
$ irq web new shop
$ irq web add feature shop orders
$ irq web add route shop 'orders/[id]/cancel' post
$ irq web dev shop
```

### `dev` and `build` answer the same way

`irq web dev` runs the app in the reference interpreter. Its HTTP layer is the same Rust
code the built server uses, and the tests send the same requests to both servers and
compare the responses byte for byte.

`dev` checks the files before each request. When one has changed, it loads and checks the
app again. If the app has errors, `dev` prints them as JSON diagnostics on stdout, and
every request gets `500 {"error":"AppHasErrors"}` until they are fixed. It is for
development: the interpreter is much slower than the built server.

### Reading an app before changing it

Read `irq web map` first, then `irq web explain` for the request you are changing. In
the map, error statuses are computed by running each feature's own `status` function,
not guessed:

```console
$ irq web explain shop POST /orders/quote
{"route":{"file":"app/orders/routes/quote.irq", ...},
 "calls":["orders.quote","orders.quantity","products.find_product", ...],
 "responses":{"200":["Quote"],"400":["the body is not a valid Payload{items: list<OrderItem>}","err(InvalidQuantity)"],
              "404":["err(NotFound)"],"409":["err(OutOfStock)"],"415":[...],"500":[...]}}
```

## A feature is one namespace

Files in `app/<feature>/` have **no `mod` line**: the folder names them. `model.irq`,
`service.irq`, `errors.irq` and the route files see each other's names without a prefix.
Another feature is used with `use products`, then `products.find_product(...)` and
`products.Product`. Only `pub` items are visible across features, and cycles are rejected.

| File | Holds |
| --- | --- |
| `model.irq` | structs, enums, ID types and **pure** functions (rules): no capabilities, no effects |
| `service.irq` | operations that combine rules (and, from W3, the database) |
| `errors.irq` | only `pub fn status(error: Error) -> u32` |
| `routes/**/*.irq` | only `pub fn get/post/put/patch/delete` and their `Path`, `Query`, `Payload` structs |

Anything else in a feature folder is an error.

**`app/shared/`** holds only `model.irq`: types and rules that several features need, such
as `Money` or a validation rule. Its code is pure, and it uses no feature. Any feature may
write `use shared`, then call `shared.within(...)`. **`app/root/`** holds the app's own
routes, such as `/health`. No feature can use it.

## Routes

The URL is the feature name, with `_` written as `-`, followed by the file's path under
`routes/`. `index.irq` stands for the folder itself, and `[name]` is a parameter. The
function name is the HTTP method:

```text
pub struct Path
  id: i64

pub fn get(path: Path) -> Product | err(NotFound)
  body:
    return ok(try find_product(ProductId(value: path.id)))
```

A route's parameters must use these names and types, in this order:

| Parameter | Filled from | When it does not fit |
| --- | --- | --- |
| `path: Path` | `[name]` URL segments; each field is `str` or an integer type, one per segment | `404` (the URL does not match) |
| `query: Query` | `?a=1&b=x`; fields are `str`, `bool`, integers or `opt` of one (missing = `none`) | `400` with `"field"`; unknown and repeated keys are rejected |
| `payload: Payload` | the JSON body, decoded strictly ([guide §13](guide.md#13-strings-and-json)) | `415` without `Content-Type: application/json`; `400` with the `"field"` where decoding stopped, such as `items[1].quantity` |
| `clock: Clock`, `env: Env`, `db: Db` | granted by the server | — |

(`body` is reserved by the language for the `body:` section, hence `payload`.)

`GET` and `DELETE` take no payload. Helpers belong in `service.irq`, not in route files.

## Responses

| The function | The response |
| --- | --- |
| returns a value | `200` with the value as JSON |
| returns `()` | `204`, no body |
| returns `err(Name)` | the status from the feature's `status`, body `{"error":"Name"}` |
| traps (overflow, contract, ...) | `500` `{"error":"InternalError","trace_id":N}`; the details go only to the log |

`errors.irq` matches on `Error`, an enum generated from every error that the feature's
routes declare. The match must be exhaustive, so a new error name cannot reach a client
without a status:

```text
pub fn status(error: Error) -> u32
  body:
    match error:
      InvalidQuantity:
        return 400
      NotFound:
        return 404
      OutOfStock:
        return 409
```

A status outside 400–599 becomes 500.

## Tests

Two kinds of test run with one command, `irq web test <app>`:

- **Rules**: `test "..."` blocks in `model.irq` and `service.irq`, next to what they check
  ([guide §11](guide.md#tests-test-and-irq-test)). Route files hold no tests.
- **HTTP behaviour**: cases in `app/<feature>/tests.http.toml`. These are data, not code:

```toml
[[case]]
name = "more than the stock is a conflict"
request = { method = "POST", path = "/orders/quote", body = { items = [{ product = { value = 2 }, quantity = 5 }] } }
expect = { status = 409, body = { error = "OutOfStock" } }
```

How a case runs and matches:
- Each request goes through the same URL decoding and route code as the servers, in the
  interpreter, with no socket.
- `body` is sent as JSON. A quoted string is sent exactly as written, for testing bad JSON.
  `content_type` overrides the `application/json` default.
- `expect.status` must match exactly.
- `expect.body` matches partially. An object needs only the keys it lists, an array
  needs the same length, and every other value must be equal. A failure names the field,
  such as `lines[1].subtotal: expected 7, got 9`.
- Keys are strict. A case has `name`, `request` (`method`, `path`, `body`,
  `content_type`) and `expect` (`status`, `body`). Any other key is an error with its line.

`--cover` adds `uncovered` to the report. It lists every route no case reaches, and every
declared error no case receives, with its status (`err(NotFound) 404`). `irq web new` and
`irq web add feature` write a first case for you.

## The database

An app's database is SQLite. Its file is `[database] path` in `irq.toml`, or
`data/<app>.db` by default, relative to where the server runs. A built server takes
`--db PATH` to use another file.

### Tables: migrations

Tables are created by SQL files in `db/migrations/`, named
`NNNN_<feature>_<what>.sql`:

```sql
-- db/migrations/0001_tasks_create.sql
CREATE TABLE tasks (
  id INTEGER PRIMARY KEY,
  title TEXT NOT NULL,
  done INTEGER NOT NULL DEFAULT 0 CHECK (done IN (0, 1))
);
```

- Every server (`dev`, `test`, `build`) applies the migrations not applied yet, in
  order, at start, and records each in `irq_migrations`.
- A migration that changes after it was applied stops the server: add a new one instead.
- **The feature in the name owns the tables the migration creates.**

### Queries

A route or service takes `db: Db` (it comes last in a route) and declares its effect:
`reads: db` to read, `writes: db` to change data.

```text
pub fn find(db: Db, id: TaskId) -> Task | err(NotFound, DbError)
  reads: db
  body:
    let task: Task = try query_one(db, "SELECT id, title, done FROM tasks WHERE id = ?", [id])
    return ok(task)
```

| Built-in | Result | Fails with |
| --- | --- | --- |
| `let rows: list<R> = try query(db, sql, [...])` | every row | `DbError` |
| `let row: R = try query_one(db, sql, [...])` | the first row | `NotFound`, `DbError` |
| `let row: opt<R> = try query_opt(db, sql, [...])` | the first row, if any | `DbError` |
| `execute(db, sql, [...])` | rows changed, `u64` | `DbError` |
| `insert(db, sql, [...])` | the new row's id, `i64` | `DbError` |

- **SQL is always a string literal.** Values are `?` in the SQL and a list written in
  place. Building SQL from strings does not compile, so **SQL injection cannot be
  written**.
- **A row `R`** is either a struct whose field names are the result's column names (use
  `AS name`), or a single column.
- **A column** holds a scalar, an `opt` of one (NULL is `none`), or a typed ID: a struct
  with one field, such as `TaskId(value: i64)`. `bool` is stored as 0 or 1.

### Checked before the app runs

`irq web check` applies the migrations to an in-memory SQLite and **prepares every SQL
literal** against the schema they build. It reports, at the line of the SQL:

- unknown tables and columns, and SQL syntax errors (SQLite's own message);
- a `?` count that differs from the number of values;
- `query` on SQL that writes, and `execute`/`insert` on SQL that only reads;
- a row type whose fields are not exactly the result's columns, or a column declared
  `INTEGER` read into a `str` (and the reverse);
- **table ownership**: SQL that touches a table another feature owns. SQLite's authorizer
  reports which tables each statement uses, so this is exact. The fix is to call that
  feature's public function.

### One transaction per request

A route that takes `db: Db` runs in one transaction. If it returns `ok`, the changes are
committed. If it returns `err` or traps, they are rolled back: no request saves half its
work. A route that declares `writes: db` takes SQLite's write lock at the start, so
concurrent writers wait rather than fail.

`examples/web/tasks` shows this with `POST /tasks/bulk`: one invalid title, and none of the
tasks are saved.

### Tests and builds

- `irq web test` gives each `tests.http.toml` file a fresh database with the migrations
  applied. Its cases share that database in order, so one case can create what the next
  reads.
- `irq web build` of an app with a database builds with **cargo**, since SQLite comes from
  rusqlite. The versions are fixed by a lock file that ships with `irq`. The first build
  downloads and compiles SQLite (needs crates.io). Later builds reuse that work and take
  seconds. An app without a database still builds with `rustc` alone.

## What the server enforces

- Headers up to 16 KiB (431), and a body up to 1 MiB (413). `Content-Length` is required
  for a body; chunked bodies get 411.
- A 10-second read and write timeout (408), and at most 256 concurrent connections (503).
- HTTP/1.0 and HTTP/1.1 only (505). Each response closes the connection.
- No route gives 404. A known URL with another method gives 405 with `Allow`.
- `X-Content-Type-Options: nosniff` and `Cache-Control: no-store` are sent on every response.
- Request state is isolated: IRQ values have no shared memory, and a trap affects only its
  own request.

## Not yet (and where it comes)

| Missing | Phase |
| --- | --- |
| `auth:` and `CurrentUser` | W4 |
| PostgreSQL | after W4 |
| `db: fresh` inside `test` blocks | later |
| keep-alive, TLS, HTTP/2 | after 1.0 (use a reverse proxy) |
