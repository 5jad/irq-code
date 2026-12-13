#!/bin/sh
# Builds the playground into playground/dist (the page and irq_playground.wasm),
# and puts the .wasm in site/static/playground for the website.
# Serve that folder with any static file server (it needs no server code).
set -eu
cd "$(dirname "$0")/.."
cargo build --release --locked -p irq-playground --target wasm32-unknown-unknown
rm -rf playground/dist
mkdir -p playground/dist
# The page's scripts and styles live in the language website's static/ folder
# (site/static/playground), which serves the same playground at /playground.
cp playground/index.html site/static/playground/*.js site/static/playground/*.css playground/dist/
cp target/wasm32-unknown-unknown/release/irq_playground.wasm playground/dist/
cp target/wasm32-unknown-unknown/release/irq_playground.wasm site/static/playground/
echo "playground/dist is ready: e.g. python3 -m http.server -d playground/dist"
