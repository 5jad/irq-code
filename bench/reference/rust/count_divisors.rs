pub fn count_divisors(n: u64) -> Result<u64, &'static str> {
    if n == 0 { return Err("InvalidInput"); }
    let (mut c, mut i) = (0u64, 1u64);
    while i <= n / i { if n % i == 0 { c += if i == n / i { 1 } else { 2 }; } i += 1; }
    Ok(c)
}
