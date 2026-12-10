pub fn zip_sum(a: Vec<i64>, b: Vec<i64>) -> Result<Vec<i64>, &'static str> {
    if a.len() != b.len() {
        return Err("LengthMismatch");
    }
    a.iter().zip(&b).map(|(x, y)| x.checked_add(*y).ok_or("Overflow")).collect()
}
