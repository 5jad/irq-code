pub fn word_count(s: &str) -> u64 {
    s.split(' ').filter(|w| !w.is_empty()).count() as u64
}
