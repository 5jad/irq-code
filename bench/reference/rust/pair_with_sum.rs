pub fn pair_with_sum(xs: Vec<i64>, target: i64) -> Result<Vec<u64>, &'static str> {
    for j in 0..xs.len() {
        for i in 0..j {
            if xs[i] as i128 + xs[j] as i128 == target as i128 {
                return Ok(vec![i as u64, j as u64]);
            }
        }
    }
    Err("NotFound")
}
