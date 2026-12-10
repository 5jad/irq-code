pub fn longest_word(s: &str) -> String {
    let mut best = "";
    let mut best_len = 0;
    for w in s.split(' ') {
        let n = w.chars().count();
        if n > best_len {
            best = w;
            best_len = n;
        }
    }
    best.to_string()
}
