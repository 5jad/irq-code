pub fn sum_for_key(s: &str, key: &str) -> Result<i64, &'static str> {
    if s.is_empty() {
        return Ok(0);
    }
    let mut total: i64 = 0;
    for entry in s.split(';') {
        let (name, value) = entry.split_once('=').ok_or("InvalidFormat")?;
        let body = value.strip_prefix('-').unwrap_or(value);
        if name.is_empty() || body.is_empty() || !body.bytes().all(|b| b.is_ascii_digit()) {
            return Err("InvalidFormat");
        }
        let v: i64 = value.parse().map_err(|_| "Overflow")?;
        if name == key {
            total = total.checked_add(v).ok_or("Overflow")?;
        }
    }
    Ok(total)
}
