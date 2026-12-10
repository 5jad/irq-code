pub fn tribonacci(n: u32) -> Result<u64, &'static str> {
    let (mut a, mut b, mut c): (u128, u128, u128) = (0, 0, 1);
    for _ in 0..n {
        let next = a + b + c;
        a = b;
        b = c;
        c = next;
        if a > u64::MAX as u128 {
            return Err("Overflow");
        }
    }
    Ok(a as u64)
}
