# irq-web: building HTTP APIs in IRQ

> **Status:** phase W2 of [the framework study](framework/00-README.md).
> - **Works today:** features, `shared/`, routes from files, typed inputs, JSON, error
>   statuses, a native server, `dev` on the interpreter, and `new`, `add`, `map` and
>   `explain`.
> - **Also works:** `irq web test`, which runs IRQ tests and HTTP cases written as data,
>   and a SQLite database with checked SQL, migrations and one transaction per request.
> - **Also works:** `auth:` on every route, accounts with Argon2 password hashes, and
>   session tokens.
> - **Also works:** `irq web audit`, a security review list, and `irq web openapi`.
> - **Also works:** `Secrets`, named in `irq.toml`.
> - **Also works:** calls to other services through `Http`, to listed hosts only.
> - **Also works:** PostgreSQL as well as SQLite.
> - **Also works:** HTML pages that are escaped by construction, HTML forms, redirects,
>   and cookie sessions protected against CSRF.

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
| `irq web add admin <app>` | A paged, `role(admin)` HTML page per table, in the feature that owns it ([below](#a-generated-admin-irq-web-add-admin)) |
| `irq web check <app>` | Check the whole app: framework rules and types; JSON diagnostics with file and line |
| `irq web map <app> [feature]` | The app as JSON: features, what they use, their public functions and types, and routes with real error statuses, effects and calls |
| `irq web explain <app> <METHOD> <url>` | What one request does: the file, inputs, path values, calls, and every possible response |
| `irq web routes <app>` | The route table as JSON: method, path, file, inputs, output, errors |
| `irq web audit <app> [--markdown]` | What a person should review for security, with file and line ([below](#security-review-irq-web-audit)) |
| `irq web openapi <app>` | An OpenAPI 3.1 description, from the routes and types |
| `irq web test <app> [--cover]` | Run every feature's `test` blocks and `tests.http.toml` cases in the interpreter; `--cover` lists the routes and errors no case reaches |
| `irq web dev <app> [--port N] [--db FILE]` | Serve the app with the interpreter, without `rustc`; reloads when a file changes. `--db` uses another SQLite file, like a built server |
| `irq web build <app> <out>` | Compile the app into one native server executable |
| `irq web serve <app> [--native \| --interpreted] [--port N]` | Run it in production: natively when Rust is there (built once, kept in `.irq/serve/`), else on the interpreter ([below](#running-in-production-irq-web-serve)) |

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

### A generated admin: `irq web add admin`

`irq web add admin <app>` reads the tables that `db/migrations/` create. For each table
it writes `app/<feature>/routes/admin/<table>.irq` in the feature that owns the table,
because a feature's SQL reads only its own tables. The page is served at
`/<feature>/admin/<table>`. It prints the files and the URLs:

```console
$ irq web add admin tasks
{"status":"ok","kind":"web_scaffold","files":["app/accounts/routes/admin/accounts.irq","app/accounts/model.irq","app/tasks/routes/admin/tasks.irq","app/tasks/model.irq"],"urls":["/accounts/admin/accounts","/tasks/admin/tasks"]}
```

Each page:

- is `auth: role(admin)`: `401` without a session, `403` without the role;
- shows 50 rows a page, ordered by the primary key, through `query_page`. `?number=N`
  picks the page, and the page links to the previous and next ones;
- shows only `INTEGER` and `TEXT` columns. A nullable column is an `opt<...>` field;
- never shows a column whose name contains `password`, `hash`, `token`, `secret`, `salt`
  or `key`.

The row types (`<Table>AdminRow`, `<Table>AdminPage`) are added at the end of the
feature's `model.irq`. That is the one place where a scaffolding command adds to an
existing file. It still overwrites nothing, and it refuses to run if any of the pages
exists already. The pages are plain IRQ, so edit them freely: add a link to a detail
page or a form that changes a row.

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
  auth: none
  body:
    return ok(try find_product(ProductId(value: path.id)))
```

When two routes could match a URL, the one with a literal segment wins over the one with
a parameter in the same place: `routes/all.irq` answers `/tasks/all`, and `[id].irq`
does not.

A route's parameters must use these names and types, in this order:

| Parameter | Filled from | When it does not fit |
| --- | --- | --- |
| `path: Path` | `[name]` URL segments; each field is `str` or an integer type, one per segment | `404` (the URL does not match) |
| `query: Query` | `?a=1&b=x`; fields are `str`, `bool`, integers or `opt` of one (missing = `none`) | `400` with `"field"`; unknown and repeated keys are rejected |
| `payload: Payload` | the JSON body, decoded strictly ([guide §13](guide.md#13-strings-and-json)) | `415` without `Content-Type: application/json`; `400` with the `"field"` where decoding stopped, such as `items[1].quantity` |
| `user: CurrentUser` | the session of the request (`auth: user` or `role(...)` only) | `401`/`403` before anything else ([below](#who-may-call-a-route)) |
| `clock: Clock`, `env: Env`, `secrets: Secrets`, `http: Http`, `uploads: Uploads`, `mail: Mail`, `events: Events`, `sandbox: Sandbox`, `db: Db` | granted by the server | — |

(`body` is reserved by the language for the `body:` section, hence `payload`.)

`GET` and `DELETE` take no payload. Helpers belong in `service.irq`, not in route files.

## Responses

| The function | The response |
| --- | --- |
| returns a value | `200` with the value as JSON |
| returns `()` | `204`, no body |
| returns `err(Name)` | the status from the feature's `status`, body `{"error":"Name"}` |
| returns `err(Name, msg)` | the same status, body `{"error":"Name","message":"msg"}` |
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

### Kept pages: `cache:`

```text
# GET /about
pub fn get() -> Html
  auth: none
  cache: 5m
  body:
    ...
```

- `cache: 30s`, `5m` or `1h` (at most a day) keeps a route's answer in the server's
  memory. The same URL (path and query) is answered from memory until the time is up,
  without running the route.
- Only a public `get` may have it (`auth: none`): a kept answer is shared by every
  visitor, so a page that depends on who asks can never be kept. A route with `cache:`
  cannot write either.
- Only a `200` without a cookie is kept, at most 1 MiB, for at most 1000 URLs.
- **Any change empties the cache.** A request other than GET, HEAD or OPTIONS that
  succeeds forgets every kept answer, so a page never shows data older than the last
  change made through the server. A change made another way (a job, a migration, another
  program on the database) shows once the time is up.
- A kept answer says `Cache-Control: public, max-age=<seconds left>` and carries an
  `ETag`. A browser that sends it back in `If-None-Match` gets `304` without the body.
- `irq web dev` keeps answers the same way; `irq web test` empties the cache with each
  test file's fresh database.

## Languages: `[i18n]`

```toml
# irq.toml
[i18n]
languages = ["ar", "en"]   # the default first
```

```toml
# locales/ar.toml: every key           # locales/en.toml
Welcome = "أهلاً وسهلاً"                 Welcome = "Welcome"
Contact = "تواصل معنا"                   Contact = "Contact us"
```

```text
use i18n

# GET /
pub fn get(lang: i18n.Lang) -> Html
  auth: none
  cache: 1m
  body:
    let heading: Html = element("h1", {}, [text(i18n.t(lang, i18n.Welcome))])
    let site: Html = element("div", {"lang": i18n.code(lang), "dir": i18n.dir(lang)}, [heading])
    return page(i18n.t(lang, i18n.Welcome), [site])
```

- The framework makes a feature `i18n` from the files, in plain IRQ: `enum Lang` (one
  variant per language: `Ar`, `En`), `enum Text` (one variant per key), and
  `t(lang, key) -> str`, `dir(lang) -> str` (`"rtl"` for Arabic, Persian, Hebrew, Urdu,
  Kurdish (Sorani) and the like, else `"ltr"`), `code(lang) -> str`, `pick(code) -> Lang`
  and `languages() -> list<Lang>`. **A key that does not exist is a type error** where it
  is used (`i18n.Leed`), like any unknown name.
- A key is CamelCase; a text is one quoted line (`\"`, `\\`, `\n`, `\t`). Each key once.
- The default language's file gives every key. A key another language lacks shows the
  default's text, and `irq web check` lists it under `warnings` (`missing_translation`);
  a key that only another language has is an error.
- **A route takes `lang: i18n.Lang`** (after `user`) to answer in the visitor's
  language: `?lang=en` when it is one of the app's, else the best match of the browser's
  `Accept-Language` (by `q`; `en-GB` counts as `en`), else the default. The query field
  `lang` is allowed beside the route's own `Query`. In OpenAPI it is an optional query
  parameter.
- A kept page (`cache:`) that takes `lang` is kept once per language and says
  `Vary: Accept-Language`.
- An app's own feature cannot be called `i18n`, and `locales/` without `[i18n]` is an
  error.

## Tests

Two kinds of test run with one command, `irq web test <app>`:

- **Rules**: `test "..."` blocks in `model.irq` and `service.irq`, next to what they check
  ([guide §11](guide.md#tests-test-and-irq-test)). Route files hold no tests.
- **Database code**: a test in `service.irq` that starts with `db: fresh` gets `db: Db`, a
  new database with every migration applied, removed after the test. No test sees what
  another wrote:

```irq
test "an owner only reaches their own tasks"
  db: fresh
  body:
    match title("buy tea"):
      ok(t):
        match create(db, accounts.AccountId(value: 1), t):
          ok(task):
            match find(db, accounts.AccountId(value: 2), task.id):
              ok(found):
                assert(false)
              err(e):
                assert(true)
          err(e):
            assert(false)
      err(e):
        assert(false)
```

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

An app's database is SQLite by default. Its file is `[database] path` in `irq.toml`, or
`data/<app>.db` by default, relative to where the server runs. A built server takes
`--db PATH` to use another file. PostgreSQL is a setting away
([below](#postgresql)).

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
| `let p: Page<R> = try query_page(db, sql, [...], number, size)` | one page of rows | `DbError` |

- **SQL is always a string literal.** Values are `?` in the SQL and a list written in
  place. Building SQL from strings does not compile, so **SQL injection cannot be
  written**.
- **A row `R`** is either a struct whose field names are the result's column names (use
  `AS name`), or a single column.
- **A column** holds a scalar, an `opt` of one (NULL is `none`), or a typed ID: a struct
  with one field, such as `TaskId(value: i64)`. `bool` is stored as 0 or 1, `dec` as
  its exact text (`"19.99"`) in a `TEXT` column, and `f64` as a floating-point number
  (`REAL` in SQLite, `DOUBLE PRECISION` in PostgreSQL), so SQL can compare, sort and
  average it (`AVG(value)` reads back as an `f64`).

#### Pages: `query_page`

```text
pub struct Page<T>
  items: list<T>
  number: u64
  more: bool

pub fn page_of(db: Db, number: u64) -> Page<Task> | err(DbError)
  reads: db
  body:
    let p: Page<Task> = try query_page(db, "SELECT id, title, done FROM tasks ORDER BY id", [], number, 20)
    return ok(p)
```

- `query_page` fills **your own struct** whose fields are exactly `items: list<R>`,
  `number: u64` and `more: bool` (a generic `Page<T>` serves every list).
- Pages count from 0. It adds `LIMIT ? OFFSET ?` itself and reads `size + 1` rows, so
  `more` is exact without a `COUNT(*)`. A size outside 1..1000 becomes the nearest; a
  page past the end is empty.
- `irq web check` requires `ORDER BY` (end it with a unique column, such as `id`, so pages
  never repeat or skip rows) and refuses a `LIMIT` or `OFFSET` of the SQL's own.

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

- `irq web test` gives each `db: fresh` test, and each `tests.http.toml` file, a fresh
  database with the migrations applied. Its cases share that database in order, so one case can create what the next
  reads.
- `irq web build` of an app with a database builds with **cargo**, since SQLite comes from
  rusqlite. The versions are fixed by a lock file that ships with `irq`. The first build
  downloads and compiles SQLite (needs crates.io). Later builds reuse that work and take
  seconds. An app without a database still builds with `rustc` alone.

## Who may call a route

**Every route says who may call it**, as its first section. A route without it does not
compile, so no endpoint can be left open by forgetting.

| `auth:` | Who | Otherwise |
| --- | --- | --- |
| `none` | anyone (a public route) | — |
| `user` | a request with a valid session | `401 {"error":"Unauthorized"}` |
| `role(admin)` | a session with that role | `401` without a session, `403 {"error":"Forbidden"}` without the role |

The check runs before the route reads its path, query or body. A client that is not
allowed learns nothing else about the route.

```text
# GET /tasks: the caller's tasks.
pub fn get(user: CurrentUser, db: Db) -> list<Task> | err(DbError)
  auth: user
  reads: db
  body:
    let tasks: list<Task> = try all(db, accounts.AccountId(value: user_id(user)))
    return ok(tasks)
```

- **`user: CurrentUser`** is who is calling. Only the framework makes one, from the
  session: IRQ code cannot build, store or compare it, so an identity cannot be
  forged. Read it with `user_id(user)` and `has_role(user, "admin")`.
- **Sessions** are bearer tokens: a client sends `Authorization: Bearer <token>`.
  - `start_session(db, user_id, roles)` creates one inside the request's transaction and
    returns its token: 32 random bytes in hex, valid for 30 days.
  - `end_session(user)` ends the session the request came with.
  - The database keeps only each token's SHA-256, in the framework's `irq_sessions`
    table, which no feature's SQL can touch.
  - Bearer tokens are not sent by browsers on their own, so CSRF does not apply to them.
- **Passwords**: `hash_password(password)` gives an Argon2id hash with a random salt,
  and `verify_password(password, hash)` checks one.
- An app with `auth: user` routes, sessions or passwords uses the native runtime, so
  it builds with cargo, like an app with a database.

### One-time tokens: confirming an address, resetting a password

```text
# When the account is made: mail a link that confirms the address.
let token: str = try issue_token(db, "confirm_email", id, 1440)
try send_mail(mail, email, "Confirm your address", "https://site.example/confirm?token=" + token)

# When the link is opened:
let id: i64 = try redeem_token(db, "confirm_email", payload.token)
```

| Built-in | Result | Fails with | Effect |
| --- | --- | --- | --- |
| `issue_token(db, "purpose", user_id, minutes)` | the token, `str` | `DbError` | `writes: db` |
| `redeem_token(db, "purpose", token)` | the user id, `i64` | `InvalidToken`, `DbError` | `writes: db` |

- **The purpose is a literal** of lowercase letters and `_`. A token is good only for
  its own purpose: a confirmation link never resets a password.
- **A token works once.** Redeeming deletes it; of two requests with the same token,
  one wins. It also stops working after `minutes` (1 minute to a week).
- **Only the newest link works.** Issuing a token ends the user's earlier tokens for
  the same purpose, and expired tokens are cleared.
- **Nothing to tell apart.** An unknown, used, expired, wrong-purpose or malformed token
  is the same `InvalidToken`. For "forgot my password", answer alike whether or not the
  address has an account (mail only when it has one).
- Like sessions, a token is 32 random bytes in hex, made in the request's transaction
  (it exists only if the request succeeds), and the database keeps only its SHA-256, in
  the framework's `irq_tokens` table.

`examples/web/tasks` shows the whole flow:
- registration, where the first account is the admin;
- login with the same answer for a wrong address and a wrong password;
- logout;
- tasks each user sees only for themselves, where another user's task is `404`;
- an admin-only `GET /tasks/all`.

### Testing signed-in requests

A case can keep a value from its response and use it in later cases:

```toml
[[case]]
name = "Ada logs in"
request = { method = "POST", path = "/accounts/login", body = { email = "ada@example.com", password = "correct horse" } }
expect = { status = 200 }
save = { ada = "token" }        # the response's "token" becomes {ada}

[[case]]
name = "another user cannot see it"
request = { method = "GET", path = "/tasks/1", token = "{bob}" }   # Authorization: Bearer ...
expect = { status = 404 }
```

`{name}` works in `request.path` and `request.token`.

## Secrets

A key for a payment service or a mail password does not belong in the code or in
`irq.toml`. **The manifest lists the secrets' names, and their values come from the
environment:**

```toml
[secrets]
names = ["PAYMENT_KEY"]
```

```text
pub fn post(payload: Payload, secrets: Secrets) -> Receipt | err(NotConfigured)
  auth: user
  reads: secrets
  body:
    match read_secret(secrets, "PAYMENT_KEY"):
      some(key):
        ...
      none:
        return err(NotConfigured)
```

- `read_secret(secrets, "NAME") -> opt<str>` reads one secret. `none` means it is not set.
- The name is a string literal, and `irq web check` requires it in `[secrets] names`. So
  the manifest is the complete list of what the app can read, and no code can read
  `PATH` or another variable through it.
- A function that reads one declares `reads: secrets`, and so does everything that
  calls it. The signatures show which routes can reach a secret.
- At start, every server warns on stderr about each listed secret that is not set:
  `{"level":"warn","secret_missing":"PAYMENT_KEY"}`. It prints names only, never values.
  Request logs never contain bodies or secrets.
- `irq web audit` lists every route that reads a secret, so a reviewer can check that the
  value does not reach a response.

## Pages: HTML

A route can answer a web page instead of JSON. HTML is a type of its own, `Html`, and **a
piece of it can only be made in ways that cannot inject markup**:

| Built-in | Gives |
| --- | --- |
| `text(s)` | the text `s`, escaped (`&`, `<`, `>`, `"`, `'`) |
| `element("p", {"class": "note"}, [children])` | one element with attributes and children |
| `fragment([a, b])` | pieces side by side |
| `page(title, [body])` | a whole document: doctype, UTF-8, viewport, escaped title |
| `trusted_html(s)` | `s` as HTML, unescaped: the one way around, and `irq web audit` lists every use |

```text
# GET /: the sign-in page.
pub fn get(query: Query) -> Html
  auth: none
  body:
    let email: Html = element("input", {"type": "email", "name": "email", "required": ""}, [])
    let send: Html = element("button", {"type": "submit"}, [text("Sign in")])
    return page("Sign in", [element("form", {"method": "post", "action": "/pages/login"}, [email, send])])
```

What the compiler checks:

- **Element names** are literals from a fixed list of 66. It has no `script`, `style`,
  `iframe`, `object`, `embed` or `base`, so no element runs code or loads another
  document. Stylesheets and scripts come only from the app's own files
  ([below](#styles-scripts-and-static-files)).
- **Attributes** are a map written in place, with literal names from a fixed list, plus
  `aria-*` and `data-*`. There are no `on...` handlers and no `style`.
- **Values** are always escaped.
- `br`, `hr`, `img` and `input` take no children.
- **A `str` is never `Html`.** `Html` cannot be a field of a struct or an enum, and
  `decode_json` cannot produce it. Structs come from requests and databases, and
  HTML stored there would not have been escaped.

What happens at run time:

- **`href`, `src` and `action` values** that name a scheme other than `http`, `https`
  or `mailto` (`javascript:`, `data:`, ...) become `#`. Hidden tabs and case do not help:
  `JaVa	ScRiPt:` is caught too.
- **A route returning `Html`** answers `200` with `Content-Type: text/html;
  charset=utf-8` and a strict policy:
  `default-src 'none'; style-src 'self'; script-src 'self'; img-src 'self' https: data:; font-src 'self'; connect-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'`.
  The page can use its own files, call its own API and post its own forms, and nothing
  inline runs.

The interpreter and compiled programs build HTML from one shared file, so `dev` and a
built server send the same bytes.

### Styles, scripts and static files

Files in the app's `static/` folder are served at `/static/<path>`:
`static/css/site.css` is `/static/css/site.css`. A page uses them with two built-ins:

| Built-in | Gives |
| --- | --- |
| `stylesheet("/static/site.css")` | `<link rel="stylesheet" href="/static/site.css">` |
| `script("/static/app.js")` | `<script src="/static/app.js" defer></script>` |

```text
pub fn get() -> Html
  auth: none
  body:
    let logo: Html = element("img", {"src": "/static/logo.png", "alt": "Logo"}, [])
    return page("Home", [stylesheet("/static/site.css"), script("/static/app.js"), logo])
```

What the compiler and `irq web check` enforce:

- **The path is a literal** that starts with `/static/` and ends with `.css` (for
  `stylesheet`) or `.js` (for `script`), and **the file exists**. A page cannot load a
  stylesheet or a script named by a request or a database.
- **No inline code.** There is still no `style` attribute, no `<style>`, no inline
  `<script>` and no `on...` handler. The page's policy now reads
  `style-src 'self'; script-src 'self'; font-src 'self'; connect-src 'self'`, so a script
  of `static/` runs and may call the app's own API, and nothing injected into a page can
  run.
- **Known types only**, each sent with a fixed `Content-Type` and `nosniff`: css, js,
  mjs, png, jpg, jpeg, gif, webp, avif, svg, ico, woff2, woff, txt and pdf, plus the
  error pages `static/errors/<status>.html`.
- **Plain names**: letters, digits, `-`, `_` and `.`. No hidden files (`.env`), and no
  links that could lead out of the folder.
- **Size**: at most 5 MiB a file and 50 MiB in all.
- `/static/...` belongs to the folder: no feature may be named `static`.

How they are served:

- `GET` and `HEAD` only. Any other method is `405`, and a missing file is `404`. Only an
  exact file name matches, so `..` and encoded tricks find nothing.
- Every file has an `ETag` and `Cache-Control: no-cache`. The browser asks each time and
  gets `304 Not Modified` while the file is unchanged.
- A file is sent with `Content-Security-Policy: default-src 'none'; sandbox`, so an SVG
  opened on its own runs nothing.
- `irq web dev` reads the folder on every change, so an edited stylesheet shows on the
  next request. **`irq web build` puts the files inside the binary**: the server needs
  nothing beside it.
- `irq web new` starts every app with `static/site.css` and a home page that uses it.
- `/favicon.ico` and `/robots.txt` are `static/favicon.ico` and `static/robots.txt`,
  since browsers and crawlers ask for them at the root. Without the file they are `404`.

### Error pages

A browser that opens a URL sends `Accept: text/html`. For such a request an error (any
status from 400) is a page, not JSON:

- `static/errors/<status>.html` when the app has one, such as `static/errors/404.html`.
  These are the only `.html` files `static/` may hold; every other page is a route.
- Otherwise a short page of the server's own: the status, its reason and a link home,
  styled by `static/site.css` when the app has one.

A request that does not ask for HTML (`fetch`, `curl`, `irq web test`) still gets
`{"error": "..."}`. Headers such as `Allow` and `Retry-After` are kept.

### Forms

A `Payload` whose fields are all scalars, or `opt` of one, also accepts an HTML form
(`application/x-www-form-urlencoded`). The rules are as strict as for JSON:

- An unknown or repeated field is `400` with its `field`.
- A missing field is `400`, except for two kinds:
  - **`opt`**: a missing or empty value is `none`;
  - **`bool`**: an unticked checkbox sends nothing, which means `false`. `on` and `true`
    mean `true`.
- A `Payload` with a list or a struct field takes JSON only.

### Redirects and cookie sessions

| Built-in | Answers |
| --- | --- |
| `redirect("/tasks")` | `303 See Other` to that page |
| `sign_in("/tasks", token)` | the same, and sets the session cookie to `token` (from `start_session`) |
| `sign_out("/")` | the same, and clears the cookie (call `end_session(user)` too) |

- **A redirect goes to a path inside the app.** A literal such as `"https://..."` or
  `"//host"` does not compile. A value built at run time that is not a local path
  goes to `/`. There are no open redirects.
- **The cookie** is `irq_session=<token>; Path=/; HttpOnly; Secure; SameSite=Strict`,
  valid for 30 days. Scripts cannot read it, and other sites cannot make the browser
  send it.
- **`auth: user` accepts the cookie or a bearer token.**
- **CSRF:** a request that changes data counts the cookie only when its `Origin` is
  this host (or, with no `Origin`, when the browser does not mark it cross-site). A form
  posted from another site is treated as having no session.

`examples/web/tasks` has a sign-in page (`GET /`), a form login (`POST /pages/login`),
the user's task list with an add form, and sign-out. Its tests post a task titled
`<script>alert(1)</script>` and find it shown as text, and they post the same form from
another origin and get `401`.

## Files: uploads and downloads

A form can send files. A `Payload` field of type `Upload` (or `opt<Upload>` for an
optional one) takes a file, and the route gets `uploads: Uploads` to keep it:

```text
pub struct Payload
  title: str
  file: Upload

# POST /photos: a form with `title` and `file` (multipart/form-data).
pub fn post(payload: Payload, user: CurrentUser, uploads: Uploads, db: Db) -> Photo | err(InvalidTitle, DbError)
  auth: user
  writes: db, uploads
  body:
    let t: str = try title(payload.title)
    let id: str = save_upload(uploads, payload.file)
    ...
```

| Built-in | Gives |
| --- | --- |
| `upload_name(f)` | the file's name as the browser sent it, without folders or control characters |
| `upload_type(f)` | its type, **read from its content** (`image/png`, ...) |
| `upload_size(f)` | its size in bytes (`u64`) |
| `save_upload(uploads, f)` | keeps it and gives its id (`str`), such as `3f9c...e1.png`. Declare `writes: uploads` |
| `download(uploads, id)` | `Download` for a route to answer, or `err(NotFound)`. Declare `reads: uploads` |
| `delete_upload(uploads, id)` | removes it, or `err(NotFound)`. Declare `writes: uploads` |
| `thumbnail(uploads, id, width)` | a smaller copy of a stored PNG or JPEG as a new id, or `err(NotFound, InvalidImage)`. Declare `writes: uploads` |

Keep the id in your table and send the file back from a route that returns `Download`:

```text
# GET /photos/:id/file
pub fn get(path: Path, uploads: Uploads, db: Db) -> Download | err(NotFound, DbError)
  auth: none
  reads: db, uploads
  body:
    let photo: Photo = try find(db, path.id)
    let file: Download = try download(uploads, photo.file)
    return ok(file)
```

### Thumbnails

`thumbnail(uploads, id, width)` makes a copy of a stored image, `width` pixels wide and
the same shape. Its result is the new copy's id, so keep it next to the original's:

```text
let file: str = save_upload(uploads, f)
let mut thumb: str = file
match thumbnail(uploads, file, 320):
  ok(small):
    thumb = small
  err(e):
    pass
```

- **Formats.** It reads PNG and JPEG. The copy has the original's format, and a JPEG is
  written at quality 85. GIF, WebP or anything that does not decode is
  `err(InvalidImage)`; the example above then shows the original instead.
- **Size.** An image narrower than `width` keeps its size and is never enlarged. The
  width is kept within 1..2048.
- **Limits.** Decoding stops before it starts for an image over 8192 pixels a side or
  256 MiB of memory, so a small file that claims a huge size cannot exhaust the server.
- **When it is kept.** The copy is kept only if the request succeeds, like
  `save_upload`, and it works on a file saved earlier in the same request. Delete it with
  `delete_upload` when its photo goes.

`examples/web/photos` is a whole app: upload with a thumbnail, list, download and delete,
with tests.

### What is checked

- **The type comes from the file's content**, never from its name or what the browser
  says. A program named `photo.png` is refused: `415 UnsupportedFileType` with the field.
  `[uploads] types` lists the types allowed: `image/png`, `image/jpeg`, `image/gif` and
  `image/webp` by default; `application/pdf` and `text/plain` may be added. There is no
  SVG and no HTML: they can carry scripts.
- **A file field cannot be faked.** Each file of a request gets a random handle that
  only this request knows. A text field holding a handle is `400`, and a `Payload` with
  files takes `multipart/form-data` only: JSON and plain forms are `415`.
- **A file is kept only when the request succeeds** (a status below 400), like a
  database transaction. `save_upload` and `delete_upload` take effect then. If a later
  check fails, nothing is kept, and files nobody saved are removed.
- **Size**: a form with files may be up to `[uploads] max_bytes` (10 MiB by default);
  more is `413`, refused before it is read.
- **`Upload` is a `Payload` field only, and `Download` a route's answer only.** Neither
  can be stored in a struct, a list or JSON. Keep the id (`str`).
- **Sending a file back** uses its type, `nosniff`, a sandbox policy, and `inline` for
  images and plain text or `attachment` for anything else. Nothing in it can run.
- Ids are 128 random bits: they cannot be guessed. Who may download a file is still
  the route's `auth:`.

### Settings

```toml
[uploads]
dir = "data/uploads"     # relative to where the server runs (to the app with `irq web dev`)
max_bytes = 10485760
types = ["image/png", "image/jpeg", "image/gif", "image/webp"]
```

A server takes `--uploads DIR` to use another folder, like `--db`.
`irq web audit` lists every route that takes files.

### Tests

A case in `tests.http.toml` sends files with `files`, and the text fields with `body`:

```toml
[[case]]
name = "Ada uploads a photo"
request = { method = "POST", path = "/photos", token = "{ada}", body = { title = "Sunset" }, files = { file = "tests/fixtures/sunset.png" } }
expect = { status = 200, body = { type = "image/png" } }
```

The paths are relative to the app. The files go through the same checks as on a
server, into a folder of the test run's own.

## Mail

A route or a job that takes `mail: Mail` sends plain-text mail:

```text
# Keeps the photo and tells its owner.
pub fn add(db: Db, mail: Mail, owner: i64, t: str) -> Photo | err(NotFound, InvalidMail, DbError)
  reads: db
  writes: db, mail
  body:
    ...
    let who: accounts.Account = try accounts.account(db, owner)
    try send_mail(mail, who.email, "Photo received", "Your photo \"" + t + "\" is saved.")
```

`send_mail(mail, to, subject, text)` declares `writes: mail` and fails with `InvalidMail`
when:

- `to` is not one plain address: exactly one `@` with text on both sides, at most 254
  characters, and no spaces, line breaks, `<>`, `,` or `;`. One call never reaches a
  second recipient, and no header can be added;
- the subject is empty, longer than 200 characters, or holds a control character;
- the text is longer than 100 000 characters or holds a control character other than a
  tab or a line break.

**Mail leaves only when the request succeeds**, like a database transaction: a request
that ends in an error or a trap sends nothing. Each message is written to the outbox
(`[mail] outbox`, `data/outbox` by default), one `.eml` file each. The subject and the
text are encoded, so what a user typed cannot become a header.

The server sends the outbox by SMTP when irq.toml says how:

```toml
[mail]
from = "Photos <noreply@photos.example>"
smtp = "smtp.example.com:465"       # TLS on connect, checked against the usual roots
user_secret = "SMTP_USER"           # names of environment variables, never the values
password_secret = "SMTP_PASSWORD"
```

- Without `smtp`, mail stays in the outbox, to be read. That is what you want while
  developing.
- `smtp` to `localhost:PORT` is sent without TLS, for a local mail catcher; any other host
  needs TLS.
- A message that is sent moves to `sent/`. One that fails is tried again after 1, 2, 4, ...
  minutes, and moves to `failed/` after 8 tries. The log names the file and the kind of
  failure, never an address or a password.
- An app that sends mail must set `from`.

In `tests.http.toml`, mail goes to an outbox of the test run's own, and a case checks
what it sent:

```toml
expect = { status = 200, mails = [{ to = "ada@example.com", subject = "Photo received", text = "is saved" }] }
```

`mails = []` checks that the case sent nothing; `text` is a part of the message.

## Live updates: server-sent events

A `get` route that returns `EventStream` keeps its connection open. From then on,
everything the app publishes to its topic reaches the browser:

```irq
# GET /rooms/:id/events
pub fn get(path: Path, events: Events) -> EventStream
  auth: none
  reads: events
  body:
    return listen(events, "room-" + to_str(path.id))

# POST /rooms/:id/messages
pub fn post(path: Path, payload: Payload, events: Events) -> () | err(Empty)
  auth: none
  writes: events
  body:
    if payload.text == "":
      return err(Empty)
    publish(events, "room-" + to_str(path.id), payload.text)
    return ok(())
```

In the browser:

```js
new EventSource("/rooms/1/events").onmessage = (e) => show(e.data);
```

The rules:

- **A failed request publishes nothing.** Messages wait until the request ends. They go
  out only if it succeeded, as mail does, so a listener never hears about a change that
  was rolled back.
- **Authorization happens before the stream opens.** The route's `auth:` and its body
  run once. Choose the topic from what the user may see, such as
  `"user-" + to_str(user_id(user))`.
- **Each line of the data is one `data:` line.** A topic has 1 to 200 bytes. A message
  over 64 KiB is not sent.
- **The server protects itself.**
  - At most half of `max_connections` streams are open at once; past that, `503`.
  - A client 256 messages behind is closed, and the browser reconnects after 3 seconds.
  - Every 15 seconds the stream sends a `: ping` comment, so the server notices when a
    client has gone.
- **There is no history.** A listener hears what is published while it is connected.
  Load the current state with an ordinary route first.
- **Streams live in one server process.** A job in the built server publishes too.
  `irq web job` runs in a process of its own, so its messages reach no stream, and
  several servers behind a proxy do not share streams.
- **What `irq web check` refuses:**
  - an `EventStream` on a method other than `get`;
  - an `EventStream` route with `cache:`;
  - `publish` without `writes: events`, and `listen` without `reads: events`.

In `tests.http.toml`, a stream answers `200` with an empty body. The integration tests
open real streams against `irq web dev` and the built server.

## Jobs: work on a schedule

A job is a `pub fn` of a feature's `service.irq` that the server runs every so often:

```toml
[jobs.report]
run = "photos.report"
every = "1d"          # "30s", "5m", "1h" or "1d": from 10 seconds to 30 days
```

```text
# Every user hears how many photos they keep.
pub fn report(mail: Mail, db: Db) -> () | err(InvalidMail, DbError)
  reads: db
  writes: mail
  body:
    ...
```

- A job takes only what the server grants, by these names and in this order:
  `clock: Clock`, `env: Env`, `secrets: Secrets`, `http: Http`, `uploads: Uploads`,
  `mail: Mail`, `db: Db`. It returns `()`, or `() | err(...)`.
- It runs like a request: in one database transaction, rolled back on an error or a
  trap. Its files and mail are kept only when it succeeds.
- Each job runs `every` after its last run ended (the first time, `every` after the
  server started), so a job never overlaps itself. Every run logs one line:
  `{"job":"report","status":"ok","ms":12}`, or `"status":"failed"` with `why`.
- `irq web dev` runs jobs too, and follows changes to `[jobs]`.
- `irq web job <app> <name> [--db FILE]` runs a job once now. Use it from cron when a
  server is not running all the time; its mail waits in the outbox.
- A case in `tests.http.toml` runs a job with `job = "report"` instead of `request`. It
  answers `200` when the job succeeds, and `500` with `{"error": ...}` when it fails.

## Calling other services: `Http`

```toml
[http]
allow = ["api.payments.example"]
```

```text
pub fn post(payload: Payload, http: Http) -> str | err(HttpError)
  auth: user
  writes: net
  body:
    let reply: str = try http_post(http, "https://api.payments.example/charges", encode_json(payload))
    return ok(reply)
```

- `http_get(http, url) -> str | err(HttpError)` declares `reads: net`, and
  `http_post(http, url, json) -> str | err(HttpError)` declares `writes: net`.
  `http_post` sends `Content-Type: application/json`. Read the reply with `decode_json`.
- **Only the hosts in `[http] allow` can be reached, each exactly.** This is checked on
  every request, so a URL built from user input cannot reach an internal address such as
  `169.254.169.254` (SSRF). When a URL starts with a literal that names the host,
  `irq web check` checks it before the app runs.
- **HTTPS only.** Plain `http://` is accepted for `localhost`, `127.0.0.1` and `[::1]`,
  for local tests. Redirects are not followed, because a redirect could leave the
  allowed hosts.
- **Limits:** a request has 10 seconds, and a reply is at most 1 MiB. Any status other
  than 2xx, any timeout and any refused host is `HttpError`. A service that answers
  slowly or at length (a language model, a report) can raise both, up to 300 seconds and
  16 MiB; `irq web audit` lists raised limits:

  ```toml
  [http]
  allow = ["api.model.example"]
  timeout_seconds = 120   # 1 .. 300; default 10
  max_reply_kib = 4096    # 1 .. 16384; default 1024
  ```

### Headers: `http_get_with` and `http_post_with`

Most APIs want a key in a header. The `_with` forms take the headers as a
`map<str, str>`, and the key comes from `Secrets`, never from the source:

```text
pub fn post(payload: Payload, secrets: Secrets, http: Http) -> str | err(HttpError, NoKey)
  auth: user
  reads: secrets
  writes: net
  body:
    let key: str = match read_secret(secrets, "MODEL_KEY"):
      some(k): k
      none: ""
    if key == "":
      return err(NoKey)
    let headers: map<str, str> = {"Authorization": "Bearer " + key}
    let reply: str = try http_post_with(http, "https://api.model.example/v1/chat", encode_json(payload), headers)
    return ok(reply)
```

- `http_get_with(http, url, headers)` declares `reads: net`, and
  `http_post_with(http, url, json, headers)` declares `writes: net`. Everything above
  (allowed hosts, HTTPS, no redirects, limits) applies.
- `http_post_with` sends `Content-Type: application/json` unless the headers set one.
- **No header injection.** A name must be an HTTP token, and a value with a line break or
  another control character fails the call with `HttpError` before anything is sent, so
  text from a request cannot add a header of its own.
- The client sets `Host`, `Content-Length`, `Transfer-Encoding`, `Connection` and the
  other connection headers itself; setting one is `HttpError`.

### Streaming a reply: `http_post_stream`

A language model writes its answer a few words at a time. `http_post_stream` passes
each piece to the browser as it arrives, through an [event stream](#live-updates-server-sent-events),
and returns the whole text when the reply ends:

```text
# POST /chat
pub fn post(payload: Payload, secrets: Secrets, http: Http, events: Events) -> str | err(HttpError)
  auth: user
  reads: secrets
  writes: events, net
  body:
    let headers: map<str, str> = {"Authorization": "Bearer " + key_of(secrets)}
    let paths: list<str> = ["/choices/0/delta/content", "/delta/text"]
    let answer: str = try http_post_stream(http, "https://api.model.example/v1/chat", encode_json(payload), headers, events, "chat-" + payload.room, paths)
    return ok(answer)
```

- `http_post_stream(http, url, json, headers, events, topic, paths)` declares
  `writes: events, net` and has the rules of `http_post_with`.
- **Server-sent events in, server-sent events out.** A reply of `data: {...}` lines is read
  as it arrives. Each event gives the first of `paths` (JSON pointers, `/a/0/b`) that
  names a string in it, and that piece goes to the streams of `topic` at once. Events
  without text, and `data: [DONE]`, are skipped. A reply that is not an event stream is one
  JSON document, read the same way and sent as one piece.
- **Unlike `publish`, the pieces go out immediately, even if the request fails later.**
  They are display text, not a change: store the answer (the returned text) when the call
  succeeds, as usual.
- The returned text is the pieces joined. The whole reply counts against `max_reply_kib`
  and `timeout_seconds`, so raise them for long answers.
- The common shapes: `/choices/0/delta/content` (OpenAI-style chat completions, DeepSeek),
  `/delta/text` (Anthropic messages), `/candidates/0/content/parts/0/text` (Gemini).

## Running code it is given: `Sandbox`

An app can check and run IRQ source it receives, such as a program a language model
wrote to compute an answer, without trusting it:

```text
pub fn post(payload: Payload, sandbox: Sandbox) -> str
  auth: user
  body:
    let checked: str = sandbox_check(sandbox, payload.source)
    return sandbox_run(sandbox, payload.source, "due", ["12000000", "8500000"])
```

| Built-in | Answer (JSON text, read it with `decode_json`) |
| --- | --- |
| `sandbox_check(sandbox, source)` | what `irq check` prints: `{"status":"ok",...}` or `{"status":"error","diagnostics":[...]}` with fixes |
| `sandbox_run(sandbox, source, function, args)` | `{"status":"ok","value":...,"stdout":...,"stderr":...}`, `err`, `trap` or `usage_error`; `args: list<str>` as on the command line |
| `sandbox_verify(sandbox, source)` | what `irq verify` prints: each contract proved, refuted with a counterexample, or unknown |

- **The code runs in a process of its own**, the `irq` program (`IRQ_BIN`, or `irq` on
  `PATH`; `irq web dev` and `irq web test` use themselves): an empty environment, no
  input, 10 seconds (30 for `verify`), a CPU cap on Unix and 1 GiB of memory on Linux,
  10 000 000 interpreter steps. It cannot read the server's secrets, files, database or
  network, whatever the source says.
- **The answer is always JSON; the built-ins never fail.** Instead of a result it can say
  `{"status":"timeout"}`, `"resource_limit"`, `"busy"` (more than 4 programs at once),
  `"unavailable"` (no `irq` program) or `"error"` (source over 256 KiB).
- Diagnostics name the file `main.irq`.
- `irq web audit` lists each route that runs code (`runs_code`). Give such a route
  `auth: user` and a rate limit of your own: every call starts a process.
- **The log** names the host and the kind of failure, never the URL, because a URL can
  carry a secret in its query.
- `irq web audit` lists every route that calls out, with the hosts it calls.

## Running in production: `irq web serve`

`irq web serve <app>` picks how to run the app:

1. **A cached native build** in `<app>/.irq/serve/` when one matches the app: the same
   routes, code, static files, `irq` version and platform. It starts at once.
2. **Otherwise, with Rust installed**, it builds one (`rustc`, or cargo for an app with a
   database, mail, HTTP or images), keeps it there, and removes older builds.
3. **Otherwise, the interpreter**, loaded once (no reloading, unlike `irq web dev`).

Its first stderr line says which, for example
`{"level":"info","event":"serve","mode":"native","build":"cached",...}` or
`{"level":"info","event":"serve","mode":"interpreter","reason":"no rustc, and no cached build"}`.
`--native` fails instead of falling back; `--interpreted` skips the build. The other
options (`--port`, `--host`, `--db`, `--uploads`) are the server's. On Unix the native
server replaces the `irq` process, so signals reach it directly.

**How fast is the interpreter?** For routes that read the database and answer JSON it
keeps up with a native build; measured on `examples/web/shop` with 8 clients,
`GET /products` gave about 7,300 requests a second interpreted and 7,500 native (the
load tool was the limit). Code that computes a lot in IRQ is where it falls behind: a
loop of 200,000 additions in a route was about 70 times slower (the native compiler may
also have simplified that loop, so take it as an upper end). That was measured before
the interpreter ran bytecode, which runs such loops 4 to 9 times faster; still, serve
such apps natively ([numbers](../bench/interp/README.md)).

**A server without Rust.** Rust is needed only where the server is built: build with
`irq web build app server` on your machine or in CI, for the server's platform, and
copy the one file. For example, in GitHub Actions:

```yaml
- run: irq web build app irq-server
- uses: actions/upload-artifact@v4
  with:
    name: irq-server
    path: irq-server
```

Put `.irq/` in `.gitignore`.

## In the editor

`irq lsp` recognises a file under `app/` of a folder with `irq.toml`:

- **Diagnostics** come from checking the whole app, as `irq web check` does, with the
  editor's unsaved buffers in place of the files on disk. A change in one file updates the
  diagnostics of every open file of the app.
- **Hover on a route's method** (`pub fn post`) shows what the request does: its
  path, `auth`, inputs, output, errors with their statuses, effects and calls. This is
  the route's entry in `irq web map`.
- **Hover and go to definition** work across features: on `products.find_product`, they
  show the signature and open `app/products/service.irq` at the function. Unqualified
  names resolve in the file's own feature.
- **Formatting** works on feature files, which have no `mod` line.

## Security review: `irq web audit`

Most rules hold by construction: SQL is literal, every route has `auth:`, and a user
cannot be forged. `irq web audit` lists what the compiler cannot judge, each with its
file and line:

| Level | Kind | What it means |
| --- | --- | --- |
| high | `write_without_where` | `UPDATE`/`DELETE` with no `WHERE` changes every row |
| review | `public_write` | an `auth: none` route changes data. Sign-up is one: are the others meant to be public? |
| review | `public_session` | a public route starts sessions (a login). Each client may try `public_writes_per_minute` times a minute; behind a proxy, set `behind_proxy = true` |
| review | `raised_limit` | a `[web]` limit is above its default |
| review | `cors_origins` | browsers on these origins may call the API with the user's token |
| review | `trusted_html` | text sent as HTML without escaping: it must never contain anything a user wrote |
| review | `calls_network` | a route calls another service: check what it sends, and to which host |
| review | `reads_secret` | a route reads a secret: check that its value never reaches a response or a log |
| review / info | `sends_mail` | a route sends mail: who receives it (review when anyone may call it: it could mail strangers) |
| review / info | `accepts_files` | a route takes files: who may send them (review when anyone may), and whether anything deletes them |
| review | `row_chosen_by_url` | a route with `[id]` reads or changes a row with a single `WHERE` condition. If rows belong to users, add the owner (`AND owner = ?`) |

The last one is a heuristic. It catches the common "edit another user's record" bug
(IDOR), but a second condition does not prove that it is the owner. Use `--markdown` for
a table to paste into a review.

## OpenAPI: `irq web openapi`

It prints an OpenAPI 3.1 document. Nothing in it is written by hand:

- **Paths** come from the route files, with `[id]` written as `{id}`.
- **Parameters and bodies** come from `Path`, `Query` and `Payload`. Every non-`opt`
  field is required, and no other field is allowed.
- **Schemas** come from the structs and enums, as IRQ encodes them in JSON, named with
  their feature (`tasks.Task`).
- **Error responses** come from each feature's `status`, plus 400/404/415 for inputs and
  500 for traps.
- **Security** comes from `auth:`: a bearer scheme on non-public routes, and 401/403.

`x-irq-file` on each operation names the route file. The examples' documents pass
`openapi-spec-validator`.

### PostgreSQL

```toml
[database]
engine = "postgres"
url_secret = "DATABASE_URL"     # the variable that holds the URL, never the URL
```

The same app code runs on PostgreSQL:

- **The address** comes from the environment variable `url_secret` names. It is never
  printed. TLS is used when the server offers it, and `sslmode=require` in the URL
  requires it, checked against the Mozilla roots.
- **SQL keeps `?`.** The runtime numbers the placeholders (`$1`, `$2`, ...), and
  `insert` asks for the new id with `RETURNING <primary key>`.
- **Migrations stay in the portable subset**: `INTEGER PRIMARY KEY`, `INTEGER`, `TEXT`,
  `NOT NULL`, `DEFAULT`, `CHECK`, `UNIQUE`, `ALTER TABLE ... ADD COLUMN` and indexes. On
  PostgreSQL, `INTEGER PRIMARY KEY` becomes a `BIGINT` identity column and `INTEGER`
  becomes `BIGINT`. `irq web check` refuses SQLite-only words (`AUTOINCREMENT`, `PRAGMA`,
  `WITHOUT ROWID`, `STRICT`).
- **Static checks are the same.** Every query is still prepared against the
  migrations' schema in SQLite, so `irq web check` needs no PostgreSQL server.
- **Transactions:** one per request, as with SQLite. Writers do not wait for each other
  as they do in SQLite. Use `UNIQUE` and other constraints for rules that must hold
  under concurrent requests (the tasks app's unique email is one).
- **Servers:** connections are pooled. `irq web test` gives each `tests.http.toml` file
  a fresh schema and drops it afterwards.
- **Builds:** an app on PostgreSQL builds with the `postgres` feature of the server's
  cargo project. Other apps do not compile the PostgreSQL client.

The tasks app passes all its HTTP cases on PostgreSQL, and its built server answers like
`dev` byte for byte. CI runs this against a PostgreSQL 16 service.

## What the server enforces

- Headers up to 16 KiB (431), and a body up to `max_body_bytes` (413). `Content-Length` is
  required for a body; chunked bodies get 411.
- A read and write timeout of `timeout_ms` (408), and at most `max_connections`
  concurrent connections (503).
- HTTP/1.0 and HTTP/1.1 only (505).
- **Keep-alive.** An HTTP/1.1 connection stays open for the next request unless it sends
  `Connection: close` (HTTP/1.0 only with `Connection: keep-alive`). An open connection
  waits at most 5 seconds (or `timeout_ms`, if shorter) for its next request and carries
  at most 100. When three quarters of `max_connections` are in use, each answer closes
  its connection, so idle connections do not hold the places new clients need. Any
  error before the body is read (400, 408, 413, 431 and so on) closes the connection.
- **A rate limit on public writes** (built servers). A route with `auth: none` and a method other than
  GET (a login, a sign-up, a contact form) takes `public_writes_per_minute` requests a
  minute from each client (default 20). More get `429 {"error":"TooManyRequests"}` with
  `Retry-After`, the seconds left in the minute. Reading is never limited, and routes
  that need a session are not counted: their callers are known.
- **The client is the connection's address.** Behind a reverse proxy every connection
  comes from the proxy, so set `behind_proxy = true`: a connection from a loopback
  address (`127.0.0.1`, `::1`) is then the proxy, and the client is the last address of
  its `X-Forwarded-For`. Anyone else's `X-Forwarded-For` is ignored, so a client cannot
  pick its own address. The limit is the built server's: `irq web dev` and `irq web
  test` serve one developer and count nothing.
- No route gives 404. A known URL with another method gives 405 with `Allow`.
- Every response carries `X-Content-Type-Options: nosniff`, `Cache-Control: no-store`,
  `Content-Security-Policy: default-src 'none'; frame-ancestors 'none'`,
  `X-Frame-Options: DENY` and `Referrer-Policy: no-referrer`. An API answers JSON, so
  nothing in it may run, be framed or leak a referrer.

### Health and metrics

Every server answers two URLs of its own:

- **`GET /health`** answers `200 {"status":"ok"}` while the server is up, unless the app
  has a `/health` route of its own (that route answers instead).
- **`GET /metrics`** answers in the Prometheus text format, and only to a client on the
  same machine whose request did not pass through a proxy (no `X-Forwarded-For`).
  Everyone else gets `404`, so a site behind Caddy never shows it to the internet. Point
  a Prometheus on the same machine at `http://127.0.0.1:<port>/metrics`. A route at
  `/metrics` is an error in `irq web check`.

| Metric | Type | Labels |
|---|---|---|
| `irq_http_requests_total` | counter | `method`, `route`, `status` |
| `irq_http_request_duration_seconds` | histogram (5 ms .. 10 s) | `method`, `route` |
| `irq_http_connections_open` | gauge | |
| `irq_uptime_seconds` | gauge | |

`route` is the route as declared (`/tasks/:id`), `/static` for files, or `unmatched`;
never the URL that was asked for, so a scan of random URLs cannot add series. An unknown
method is counted as `OTHER`.

### Settings

```toml
[web]
port = 8080
max_body_bytes = 1048576      # 1 .. 64 MiB; default 1 MiB
timeout_ms = 10000            # 100 .. 300000; default 10 s
max_connections = 256         # 1 .. 65535; default 256
public_writes_per_minute = 20 # 1 .. 10000; default 20
behind_proxy = false          # true behind Caddy or nginx on the same machine
cors = ["https://app.example"]
wasm = false                  # true: pages may run WebAssembly from static/
```

- **Defaults are the safe values**, and an unknown key is an error.
- **`irq web audit` lists every limit raised above its default.**
- **CORS is closed** unless `cors` lists origins, each exactly: a scheme and a host, no
  `*` and no path.
- **An allowed origin** gets `Access-Control-Allow-Origin` with its own value and
  `Vary: Origin`.
- **A preflight** (`OPTIONS` with `Access-Control-Request-Method`) is answered from the
  route table without running a route. It returns 204 with the URL's methods and
  `Content-Type, Authorization`.
- **Any other origin** gets no CORS headers, so the browser blocks it.
- **`wasm = true`** adds `'wasm-unsafe-eval'` to the pages' `script-src`, so a script
  from `static/` may compile a `.wasm` file (sent as `application/wasm`). Inline and
  `eval`'d scripts stay blocked, and `irq web audit` lists the setting. The language's
  site ([`site/`](../site/README.md)) uses it for its playground.
- Request state is isolated: IRQ values have no shared memory, and a trap affects only its
  own request.

## Not yet (and where it comes)

| Missing | Phase |
| --- | --- |
| TLS, HTTP/2 | after 1.0 (use a reverse proxy) |
