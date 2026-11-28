pub fn is_anagram(a: &str, b: &str) -> bool {
    let mut x: Vec<char> = a.chars().collect(); let mut y: Vec<char> = b.chars().collect();
    x.sort(); y.sort(); x == y
}
