pub fn is_perfect(n: u64) -> bool {
    if n < 2 {
        return false;
    }
    let mut total: u64 = 1;
    let mut d: u64 = 2;
    while d * d <= n {
        if n % d == 0 {
            total += d;
            if n / d != d {
                total += n / d;
            }
        }
        d += 1;
    }
    total == n
}
