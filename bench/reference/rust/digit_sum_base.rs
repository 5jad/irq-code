pub fn digit_sum_base(n: u64, base: u32) -> Result<u64, &'static str> {
    if !(2..=36).contains(&base) {
        return Err("InvalidBase");
    }
    let base = base as u64;
    let (mut n, mut total) = (n, 0u64);
    while n > 0 {
        total += n % base;
        n /= base;
    }
    Ok(total)
}
