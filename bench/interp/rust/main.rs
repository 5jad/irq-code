#![allow(warnings)]
// The IRQ functions, as `irq emit-rust bench/interp/cpu.irq` writes them.
include!(concat!(env!("IRQ_OUT"), "/irq_cpu.rs"));
use std::hint::black_box;
use std::time::Instant;

// Hand-written, idiomatic Rust for the same workloads.
fn fib(n: i64) -> i64 { if n < 2 { n } else { fib(n - 1) + fib(n - 2) } }
fn collatz(limit: i64) -> i64 {
    let mut longest = 0;
    for start in 1..limit {
        let (mut n, mut steps) = (start, 0);
        while n != 1 { n = if n % 2 == 0 { n / 2 } else { 3 * n + 1 }; steps += 1; }
        if steps > longest { longest = steps; }
    }
    longest
}
fn primes(limit: u64) -> u64 {
    let mut marks = vec![true; limit as usize];
    let mut count = 0;
    for i in 2..limit {
        if marks[i as usize] {
            count += 1;
            let mut j = i * i;
            while j < limit { marks[j as usize] = false; j += i; }
        }
    }
    count
}
fn orbit(steps: i64) -> String {
    let (mut x, mut v) = (1.0f64, 0.0f64);
    let dt = 0.001;
    for _ in 0..steps { let a = -x; let nx = x + v * dt; v += a * dt; x = nx; }
    format!("{x:.6}")
}
fn words(n: i64) -> i64 {
    let mut text = String::new();
    for i in 0..n { text.push_str(&(i % 10).to_string()); }
    text.chars().filter(|c| *c == '7').count() as i64
}

fn best<T: std::fmt::Debug>(f: impl Fn() -> T) -> (f64, T) {
    let mut best = f64::MAX; let mut out = None;
    for _ in 0..3 { let s = Instant::now(); let r = f(); best = best.min(s.elapsed().as_secs_f64()); out = Some(r); }
    (best * 1000.0, out.unwrap())
}

fn main() {
    let rows: Vec<(&str, Box<dyn Fn() -> String>, Box<dyn Fn() -> String>)> = vec![
        ("fib 30", Box::new(|| format!("{:?}", __irq_fib(black_box(30)))), Box::new(|| format!("{}", fib(black_box(30))))),
        ("collatz 100000", Box::new(|| format!("{:?}", __irq_collatz(black_box(100000)))), Box::new(|| format!("{}", collatz(black_box(100000))))),
        ("primes 2000000", Box::new(|| format!("{:?}", __irq_primes(black_box(2000000)).map(|r| r.ok()))), Box::new(|| format!("{}", primes(black_box(2000000))))),
        ("orbit 2000000", Box::new(|| format!("{:?}", __irq_orbit(black_box(2000000)))), Box::new(|| orbit(black_box(2000000)))),
        ("words 300000", Box::new(|| format!("{:?}", __irq_words(black_box(300000)))), Box::new(|| format!("{}", words(black_box(300000))))),
    ];
    for (name, irq, rust) in rows {
        let (ti, ri) = best(&irq); let (tr, rr) = best(&rust);
        println!("{name:16} irq-native {ti:8.2} ms   hand-written rust {tr:8.2} ms   ({ri} / {rr})");
    }
}
