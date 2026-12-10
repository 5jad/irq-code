pub fn is_sorted(xs: Vec<i64>) -> bool {
    xs.windows(2).all(|w| w[0] <= w[1])
}
