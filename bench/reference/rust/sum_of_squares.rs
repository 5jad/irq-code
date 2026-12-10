pub fn sum_of_squares(n: u64) -> Result<u64, &'static str> {
    let n = n as u128;
    let v = (n * (n + 1) / 2).checked_mul(2 * n + 1).ok_or("Overflow")? / 3;
    u64::try_from(v).map_err(|_| "Overflow")
}
