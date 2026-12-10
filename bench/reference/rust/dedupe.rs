pub fn dedupe(xs: Vec<i64>) -> Vec<i64> {
    let mut seen = std::collections::HashSet::new();
    xs.into_iter().filter(|x| seen.insert(*x)).collect()
}
