pub fn chunk_sums(xs: Vec<i64>, size: u64) -> Result<Vec<i64>, &'static str> {
    if size == 0 {
        return Err("InvalidSize");
    }
    let size = usize::try_from(size).unwrap_or(usize::MAX);
    xs.chunks(size)
        .map(|c| c.iter().try_fold(0i64, |acc, &x| acc.checked_add(x)).ok_or("Overflow"))
        .collect()
}
