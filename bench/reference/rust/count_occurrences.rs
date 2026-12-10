pub fn count_occurrences(s: &str, part: &str) -> Result<u64, &'static str> {
    if part.is_empty() {
        return Err("EmptyPattern");
    }
    Ok(s.matches(part).count() as u64)
}
