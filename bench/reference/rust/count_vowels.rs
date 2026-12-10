pub fn count_vowels(s: &str) -> u64 {
    s.chars().filter(|c| "aeiouAEIOU".contains(*c)).count() as u64
}
