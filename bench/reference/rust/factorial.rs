pub fn factorial(n: u64) -> Result<u64, &'static str> {
    let mut acc = 1u64;
    for i in 2..=n { acc = acc.checked_mul(i).ok_or("Overflow")?; }
    Ok(acc)
}
