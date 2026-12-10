pub fn next_power_of_two(n: u64) -> Result<u64, &'static str> {
    n.checked_next_power_of_two().ok_or("Overflow")
}
