pub fn nth_prime(n: u32) -> Result<u32, &'static str> {
    if n == 0 { return Err("InvalidInput"); }
    let (mut found, mut k) = (0u32, 1u32);
    while found < n { k += 1; let mut p = true; let mut d = 2; while d <= k / d { if k % d == 0 { p = false; break; } d += 1; } if p { found += 1; } }
    Ok(k)
}
