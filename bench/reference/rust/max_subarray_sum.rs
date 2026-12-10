pub fn max_subarray_sum(xs: Vec<i32>) -> Result<i64, &'static str> {
    let first = *xs.first().ok_or("EmptyList")? as i64;
    let (mut best, mut current) = (first, first);
    for &x in &xs[1..] {
        current = (x as i64).max(current + x as i64);
        best = best.max(current);
    }
    Ok(best)
}
