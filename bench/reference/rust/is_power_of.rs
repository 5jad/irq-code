pub fn is_power_of(n: u64, base: u64) -> Result<bool, &'static str> {
    if base < 2 {
        return Err("InvalidBase");
    }
    let mut p: u64 = 1;
    loop {
        if p == n {
            return Ok(true);
        }
        if p > n {
            return Ok(false);
        }
        match p.checked_mul(base) {
            Some(next) => p = next,
            None => return Ok(false),
        }
    }
}
