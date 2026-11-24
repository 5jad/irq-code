pub fn sum_list(xs: Vec<i64>) -> Result<i64, &'static str> {
    xs.iter().try_fold(0i64, |acc, x| acc.checked_add(*x)).ok_or("Overflow")
}
