pub fn most_common_char(s: &str) -> Result<String, &'static str> {
    let mut counts = std::collections::BTreeMap::new();
    for c in s.chars() {
        *counts.entry(c).or_insert(0u64) += 1;
    }
    let best = *counts.values().max().ok_or("EmptyString")?;
    Ok(counts.iter().find(|(_, &n)| n == best).unwrap().0.to_string())
}
