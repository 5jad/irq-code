fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

pub fn gcd_list(xs: Vec<u64>) -> u64 {
    xs.into_iter().fold(0, gcd)
}
