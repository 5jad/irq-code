pub fn mode(xs: Vec<i32>) -> Result<i32, &'static str> {
    let mut counts = std::collections::BTreeMap::new();
    for x in xs {
        *counts.entry(x).or_insert(0u64) += 1;
    }
    let best = *counts.values().max().ok_or("EmptyList")?;
    Ok(*counts.iter().find(|(_, &n)| n == best).unwrap().0)
}
