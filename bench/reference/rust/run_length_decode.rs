pub fn run_length_decode(s: &str) -> Result<String, &'static str> {
    let chars: Vec<char> = s.chars().collect();
    let mut pairs: Vec<(u128, char)> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let start = i;
        while i < chars.len() && chars[i].is_ascii_digit() {
            i += 1;
        }
        if i == start || chars[start] == '0' || i == chars.len() {
            return Err("InvalidFormat");
        }
        let digits: String = chars[start..i].iter().collect();
        // Counts too large for u128 are certainly too long.
        let n = digits.parse::<u128>().unwrap_or(u128::MAX);
        pairs.push((n, chars[i]));
        i += 1;
    }
    let total = pairs.iter().fold(0u128, |t, (n, _)| t.saturating_add(*n));
    if total > 10000 {
        return Err("TooLong");
    }
    Ok(pairs.iter().map(|(n, c)| c.to_string().repeat(*n as usize)).collect())
}
