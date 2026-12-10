pub fn parse_binary(s: &str) -> Result<u64, &'static str> {
    if s.is_empty() || !s.chars().all(|c| c == '0' || c == '1') {
        return Err("InvalidDigit");
    }
    let mut v: u64 = 0;
    for c in s.chars() {
        v = v.checked_mul(2).ok_or("Overflow")?;
        if c == '1' {
            v += 1;
        }
    }
    Ok(v)
}
