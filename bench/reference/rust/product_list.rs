pub fn product_list(xs: Vec<i64>) -> Result<i64, &'static str> {
    xs.iter().try_fold(1i64, |p, &x| p.checked_mul(x)).ok_or("Overflow")
}
