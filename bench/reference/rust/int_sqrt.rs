pub fn int_sqrt(n: u64) -> u64 {
    let (mut lo, mut hi) = (0u64, u32::MAX as u64);
    while lo < hi { let mid = lo + (hi - lo + 1) / 2; if mid <= n / mid { lo = mid } else { hi = mid - 1 } }
    lo
}
