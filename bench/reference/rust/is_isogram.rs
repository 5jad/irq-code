pub fn is_isogram(s: &str) -> bool {
    let mut seen = [false; 26];
    for c in s.chars().filter(|c| c.is_ascii_alphabetic()) {
        let i = (c.to_ascii_lowercase() as u8 - b'a') as usize;
        if seen[i] {
            return false;
        }
        seen[i] = true;
    }
    true
}
