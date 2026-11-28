pub fn reverse_digits(mut n: u64) -> Result<u64, &'static str> {
    let mut out = 0u64;
    while n > 0 { out = out.checked_mul(10).and_then(|v| v.checked_add(n % 10)).ok_or("Overflow")?; n /= 10; }
    Ok(out)
}
