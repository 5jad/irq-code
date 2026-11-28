pub fn collatz_steps(mut n: u64) -> Result<u64, &'static str> {
    if n == 0 { return Err("InvalidInput"); }
    let mut steps = 0;
    while n != 1 { n = if n % 2 == 0 { n / 2 } else { n.checked_mul(3).and_then(|v| v.checked_add(1)).ok_or("Overflow")? }; steps += 1; }
    Ok(steps)
}
