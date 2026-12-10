pub fn count_distinct_words(s: &str) -> u64 {
    let words: std::collections::HashSet<String> =
        s.split(' ').filter(|w| !w.is_empty()).map(|w| w.to_lowercase()).collect();
    words.len() as u64
}
