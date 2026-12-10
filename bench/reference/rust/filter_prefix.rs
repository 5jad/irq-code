pub fn filter_prefix(xs: Vec<String>, prefix: &str) -> Vec<String> {
    xs.into_iter().filter(|x| x.starts_with(prefix)).collect()
}
