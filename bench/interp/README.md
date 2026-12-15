# Interpreter speed

`cpu.irq` has five small workloads: recursion (`fib`), an integer loop (`collatz`), a
list sieve (`primes`), floats in a struct (`orbit`) and strings (`words`). Compare the
bytecode interpreter with the tree interpreter, and with a native build:

```sh
irq interpret bench/interp/cpu.irq fib 30
IRQ_INTERPRETER=tree irq interpret bench/interp/cpu.irq fib 30
irq run bench/interp/cpu.irq fib 30
```

On one machine (release build), in seconds:

| workload | tree | bytecode |
| --- | --- | --- |
| `fib 30` | 1.08 | 0.16 |
| `collatz 100000` | `StepLimit` after 1.95 | 0.57 |
| `primes 2000000` | 2.15 | 0.77 |
| `orbit 2000000` | 1.88 | 0.35 |
| `words 300000` | 4.50 | 3.13 |

The step budget counts tree steps or bytecode operations, so the same program can reach
`StepLimit` on one and not the other.
