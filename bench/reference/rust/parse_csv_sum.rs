pub fn parse_csv_sum(s: &str) -> Result<i64, &'static str> {
    let mut total = 0i64;
    for field in s.split(',') {
        let digits = field.strip_prefix('-').unwrap_or(field);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) { return Err("InvalidNumber"); }
        let v: i64 = field.parse().map_err(|_| "Overflow")?;
        total = total.checked_add(v).ok_or("Overflow")?;
    }
    Ok(total)
}
