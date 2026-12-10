pub fn majority_element(xs: Vec<i32>) -> Result<i32, &'static str> {
    let mut counts = std::collections::HashMap::new();
    for &x in &xs {
        *counts.entry(x).or_insert(0usize) += 1;
    }
    counts.into_iter().find(|&(_, n)| n * 2 > xs.len()).map(|(v, _)| v).ok_or("NoMajority")
}
