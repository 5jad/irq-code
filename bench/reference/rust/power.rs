pub fn power(base: i64, exp: i64) -> Result<i64, &'static str> {
    if exp < 0 { return Err("NegativeExponent"); }
    if exp == 0 || base == 1 { return Ok(1); }
    if base == 0 { return Ok(0); }
    if base == -1 { return Ok(if exp % 2 == 0 { 1 } else { -1 }); }
    let mut acc = 1i64;
    for _ in 0..exp { acc = acc.checked_mul(base).ok_or("Overflow")?; }
    Ok(acc)
}
