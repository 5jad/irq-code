pub fn safe_multiply(a: i64, b: i64) -> Result<i64, &'static str> {
    a.checked_mul(b).ok_or("Overflow")
}
