pub fn running_sum(xs: Vec<i64>) -> Result<Vec<i64>, &'static str> {
    let mut total = 0i64;
    let mut out = Vec::new();
    for x in xs { total = total.checked_add(x).ok_or("Overflow")?; out.push(total); }
    Ok(out)
}
