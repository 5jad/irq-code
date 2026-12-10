pub fn word_lengths(xs: Vec<String>) -> Vec<u64> {
    xs.iter().map(|x| x.chars().count() as u64).collect()
}
