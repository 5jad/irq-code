# IRQ playground

The IRQ checker, formatter and interpreter compiled to WebAssembly, in one static page.

- Nothing leaves the browser; no server code runs.
- Each run has a budget of 20 million steps, so an endless loop ends as a `StepLimit` trap.
- What a program prints (through `Stdout` and `Stderr`) is shown above its result.

```console
$ playground/build.sh                       # needs: rustup target add wasm32-unknown-unknown
$ python3 -m http.server -d playground/dist # then open http://127.0.0.1:8000
```

The page's scripts and styles live in `site/static/playground`, so the language website
serves the same playground at `/playground`. The page loads only its own files: no inline script and no third-party code. It works
under a strict Content-Security-Policy. Running WebAssembly needs `'wasm-unsafe-eval'` in
`script-src`, which allows compiling WebAssembly but not JavaScript `eval`.

| File | What |
| --- | --- |
| `crates/irq-playground` | The Rust side: `check`, `fmt` and `run`, as the command line answers them |
| `site/static/playground/irq.js` | Loads `irq_playground.wasm`: `IrqPlayground.load(url)` → `{check, format, run}` |
| `site/static/playground/app.js`, `examples.js`, `args.js` | The page: examples, buttons, and splitting the arguments box |
| `test.js` | Node: the examples run, and the guide's examples check, on the Wasm build |
| `browser.test.js` | Chromium (Playwright): the page works under a strict CSP |
