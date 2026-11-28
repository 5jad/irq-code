# irq-web: building HTTP APIs in IRQ

> **Status:** phase W2.1 of [the framework study](framework/00-README.md).
> - **Works today:** features, routes from files, typed inputs, JSON, error statuses, and a
>   native server.
> - **Not yet:** a database, authentication, `irq web dev` on the interpreter, `shared/`,
>   OpenAPI, and `irq web map`. These arrive in W2.2–W4.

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
    └── root/routes/health.irq    /health   (`root` routes sit at "/")
```

The full example is [`examples/web/shop`](../examples/web/shop).

## Commands

| Command | What it does |
| --- | --- |
| `irq web check <app>` | Check the whole app: framework rules and types; JSON diagnostics with file and line |
| `irq web routes <app>` | Print the route table as JSON: method, path, file, inputs, output, errors |
| `irq web build <app> <out>` | Compile the app into one native server executable |
| `irq web serve <app> [--port N]` | Build and run it |

The server listens on `127.0.0.1` at the port from `irq.toml`. Override it with
`--port N`, where `0` picks a free port, and `--host ADDRESS`. Its first stderr line is
`listening on http://...`, followed by one JSON log line per request.

## A feature is one namespace

Files in `app/<feature>/` have **no `mod` line**: the folder names them. `model.irq`,
`service.irq`, `errors.irq` and the route files see each other's names without a prefix.
Another feature is used with `use products`, then `products.find_product(...)` and
`products.Product`. Only `pub` items are visible across features, and cycles are rejected.

| File | Holds |
| --- | --- |
| `model.irq` | structs, enums, ID types and pure functions (rules) |
| `service.irq` | operations that combine rules (and, from W3, the database) |
| `errors.irq` | only `pub fn status(error: Error) -> u32` |
| `routes/**/*.irq` | only `pub fn get/post/put/patch/delete` and their `Path`, `Query`, `Payload` structs |

Anything else in a feature folder is an error.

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
| `payload: Payload` | the JSON body, decoded strictly ([guide §13](guide.md#13-strings-and-json)) | `415` without `Content-Type: application/json`, `400` otherwise |
| `clock: Clock`, `env: Env` | granted by the server | — |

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
| `Db`, SQL and migrations, plus table ownership | W3 |
| `shared/`, `irq web new/add/map/explain`, and `dev` on the interpreter | W2.2 |
| field paths in 400 errors | W2.2 |
| HTTP tests as data (`tests.http.toml`) | W3 |
| keep-alive, TLS, HTTP/2 | after 1.0 (use a reverse proxy) |
