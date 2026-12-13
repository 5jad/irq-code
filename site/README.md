# The IRQ site

The language's own website, written in IRQ with irq-web: a home page, install
instructions, the [playground](../playground/README.md) and links to the guides, in
English and Arabic (`?lang=ar`, right to left).

```sh
playground/build.sh          # builds static/playground/irq_playground.wasm
irq web test site            # IRQ tests and tests.http.toml
irq web dev site             # http://127.0.0.1:8090
```

- **No database, no sessions.** Every page is `auth: none` with `cache: 1h`, so a
  page is built once an hour per language.
- **The playground runs in the visitor's browser.** The server only sends files from
  `static/`; `[web] wasm = true` lets the page compile the checker and interpreter
  (`'wasm-unsafe-eval'`, nothing else is relaxed). `irq web audit site` lists the
  setting.
- **Text lives in `locales/en.toml` and `locales/ar.toml`.** A missing key is a warning
  from `irq web check`; add it to both files.
- The `.wasm` is built, not committed (`site/.gitignore`).

## Deploy

The site is one binary: `irq web build site irq-site-bin` (no Rust dependencies beyond
the standard library), with `static/` inside it. Run it as the irq-site example is run,
behind Caddy on the same machine (`behind_proxy = true`, port 8090): see
[`examples/web/irq-site/deploy`](../examples/web/irq-site/deploy) for the Caddyfile and
the systemd unit, and change the port and the paths. Build the `.wasm` before the
binary, so the binary carries it.
