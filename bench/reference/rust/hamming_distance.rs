pub fn hamming_distance(a: &str, b: &str) -> Result<u64, &'static str> {
    if a.chars().count() != b.chars().count() {
        return Err("LengthMismatch");
    }
    Ok(a.chars().zip(b.chars()).filter(|(x, y)| x != y).count() as u64)
}
