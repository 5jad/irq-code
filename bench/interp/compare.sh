#!/bin/sh
# Times cpu.irq compiled by IRQ against the same workloads written by hand in
# Rust, both built with rustc at opt-level 2 (what `irq run` uses). The hand-written
# version is built twice: as usual, and with overflow checks on, which is what IRQ
# always does.
set -e
here=$(dirname "$0")
irq=${IRQ:-irq}
out=$(mktemp -d)
"$irq" emit-rust "$here/cpu.irq" > "$out/irq_cpu.rs"
IRQ_OUT=$out rustc --edition 2021 -C opt-level=2 -A warnings "$here/rust/main.rs" -o "$out/plain"
IRQ_OUT=$out rustc --edition 2021 -C opt-level=2 -C overflow-checks=on -A warnings "$here/rust/main.rs" -o "$out/checked"
echo "hand-written Rust without overflow checks:"
"$out/plain"
echo "hand-written Rust with overflow checks:"
"$out/checked"
rm -rf "$out"
