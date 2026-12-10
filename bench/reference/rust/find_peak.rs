pub fn find_peak(xs: Vec<i64>) -> Result<u64, &'static str> {
    let n = xs.len();
    (0..n)
        .find(|&i| (i == 0 || xs[i] > xs[i - 1]) && (i + 1 == n || xs[i] > xs[i + 1]))
        .map(|i| i as u64)
        .ok_or("NotFound")
}
