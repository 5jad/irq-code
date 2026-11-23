fn gcd(mut a: u64, mut b: u64) -> u64 { while b != 0 { let t = a % b; a = b; b = t; } a }
pub fn lcm(a: u64, b: u64) -> Result<u64, &'static str> {
    if a == 0 || b == 0 { return Ok(0); }
    (a / gcd(a, b)).checked_mul(b).ok_or("Overflow")
}
