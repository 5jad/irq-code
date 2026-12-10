pub fn mean_truncated(xs: Vec<i64>) -> Result<i64, &'static str> {
    if xs.is_empty() {
        return Err("EmptyList");
    }
    let total: i128 = xs.iter().map(|&x| x as i128).sum();
    Ok((total / xs.len() as i128) as i64)
}
