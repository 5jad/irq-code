pub fn is_text_palindrome(s: &str) -> bool {
    let kept: Vec<char> = s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect();
    kept.iter().eq(kept.iter().rev())
}
