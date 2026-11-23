pub fn fib(n: u32) -> Result<u32, &'static str> {
    let (mut a, mut b) = (0u32, 1u32);
    for i in 0..n { if i + 1 == n { return Ok(b); } let next = a.checked_add(b).ok_or("Overflow")?; a = b; b = next; }
    Ok(a)
}
