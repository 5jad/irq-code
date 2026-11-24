pub fn count_char(s: &str, c: &str) -> Result<u64, &'static str> {
    let mut it = c.chars();
    match (it.next(), it.next()) { (Some(ch), None) => Ok(s.chars().filter(|x| *x == ch).count() as u64), _ => Err("InvalidChar") }
}
