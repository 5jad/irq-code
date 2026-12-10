pub fn search_sorted(xs: Vec<i64>, target: i64) -> Result<u64, &'static str> {
    let i = xs.partition_point(|&x| x < target);
    if i < xs.len() && xs[i] == target { Ok(i as u64) } else { Err("NotFound") }
}
