#!/bin/sh
# Builds the playground into playground/dist: the page and irq_playground.wasm.
# Serve that folder with any static file server (it needs no server code).
set -eu
cd "$(dirname "$0")/.."
cargo build --release --locked -p irq-playground --target wasm32-unknown-unknown
rm -rf playground/dist
mkdir -p playground/dist
cp playground/index.html playground/playground.css playground/irq.js playground/examples.js \
  playground/args.js playground/app.js playground/dist/
cp target/wasm32-unknown-unknown/release/irq_playground.wasm playground/dist/
echo "playground/dist is ready: e.g. python3 -m http.server -d playground/dist"
