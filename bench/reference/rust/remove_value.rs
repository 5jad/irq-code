pub fn remove_value(xs: Vec<i64>, v: i64) -> Vec<i64> {
    xs.into_iter().filter(|&x| x != v).collect()
}
