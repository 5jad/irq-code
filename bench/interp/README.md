# Interpreter and compiled speed

`cpu.irq` has five small workloads: recursion (`fib`), an integer loop (`collatz`), a
list sieve (`primes`), floats in a struct (`orbit`) and strings (`words`).

```sh
irq interpret bench/interp/cpu.irq fib 30                       # bytecode interpreter
IRQ_INTERPRETER=tree irq interpret bench/interp/cpu.irq fib 30  # tree interpreter
irq run bench/interp/cpu.irq fib 30                             # compiled through Rust
sh bench/interp/compare.sh   # compiled IRQ against the same code written by hand in Rust
```

On one machine (release build). The interpreter times are whole runs, best of 3;
the compiled times are measured inside the process by `compare.sh`.

| workload | tree | bytecode | IRQ compiled | Rust by hand | Rust by hand, overflow checks on |
| --- | --- | --- | --- | --- | --- |
| `fib 30` | 1040 ms | 146 ms | 5.8 ms | 1.7 ms | 3.8 ms |
| `collatz 100000` | `StepLimit` at 1826 ms | 493 ms | 20 ms | 11 ms | 20 ms |
| `primes 2000000` | 2050 ms | 463 ms | 7.7 ms | 5.2 ms | 6.7 ms |
| `orbit 2000000` | 1481 ms | 164 ms | 5.0 ms | 3.1 ms | 3.1 ms |
| `words 300000` | 4605 ms | 53 ms | 18 ms | 7.0 ms | 6.7 ms |

Compiled IRQ checks every integer operation for overflow, every `f64` result for
finiteness and every list index, and traps instead of wrapping or panicking. Hand-written
Rust with the same overflow checks is the fair comparison: `collatz` is even with it, and
the others are within 1.3 to 2.8 times. The rest of the gap is the `Result` that carries a
trap out of each call (`fib`), building the list by `push` (`primes`), and one `str` per
character from `split(text, "")` (`words`).

The step budget counts tree steps or bytecode operations, so the same program can reach
`StepLimit` on one and not the other.
