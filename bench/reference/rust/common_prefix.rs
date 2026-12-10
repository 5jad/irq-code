pub fn common_prefix(xs: Vec<String>) -> String {
    let Some(first) = xs.first() else { return String::new() };
    let mut prefix: Vec<char> = first.chars().collect();
    for x in &xs[1..] {
        let n = prefix.iter().zip(x.chars()).take_while(|(a, b)| **a == *b).count();
        prefix.truncate(n);
    }
    prefix.into_iter().collect()
}
