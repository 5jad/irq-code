pub fn mod_pow(base: u64, mut exp: u64, m: u64) -> Result<u64, &'static str> {
    if m == 0 || m > 4294967296 { return Err("InvalidModulus"); }
    let (mut r, mut b) = (1 % m, base % m);
    while exp > 0 { if exp % 2 == 1 { r = r * b % m; } b = b * b % m; exp /= 2; }
    Ok(r)
}
