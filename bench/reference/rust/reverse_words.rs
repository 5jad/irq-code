pub fn reverse_words(s: &str) -> String { if s.is_empty() { return String::new(); } s.split(' ').rev().collect::<Vec<_>>().join(" ") }
