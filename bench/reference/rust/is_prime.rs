pub fn is_prime(n: u64) -> bool {
    if n < 2 { return false; }
    let mut i = 2u64;
    while i <= n / i { if n % i == 0 { return false; } i += 1; }
    true
}
