pub fn second_largest(xs: Vec<i64>) -> Result<i64, &'static str> {
    let mut d = xs.clone();
    d.sort();
    d.dedup();
    if d.len() < 2 { Err("NotEnough") } else { Ok(d[d.len() - 2]) }
}
