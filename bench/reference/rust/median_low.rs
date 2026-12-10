pub fn median_low(xs: Vec<i64>) -> Result<i64, &'static str> {
    if xs.is_empty() {
        return Err("EmptyList");
    }
    let mut s = xs;
    s.sort();
    let mid = s.len() / 2;
    if s.len() % 2 == 1 {
        return Ok(s[mid]);
    }
    Ok(((s[mid - 1] as i128 + s[mid] as i128).div_euclid(2)) as i64)
}
