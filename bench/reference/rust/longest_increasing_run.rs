pub fn longest_increasing_run(xs: Vec<i64>) -> u64 {
    let (mut best, mut run) = (0u64, 0u64);
    for i in 0..xs.len() {
        run = if i > 0 && xs[i] > xs[i - 1] { run + 1 } else { 1 };
        best = best.max(run);
    }
    best
}
