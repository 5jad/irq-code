pub fn join_nonempty(xs: Vec<String>, sep: &str) -> String {
    xs.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(sep)
}
