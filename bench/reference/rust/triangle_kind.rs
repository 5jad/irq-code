pub fn triangle_kind(a: u64, b: u64, c: u64) -> Result<String, &'static str> {
    let mut s = [a, b, c]; s.sort();
    if s[0] == 0 || (s[0] as u128 + s[1] as u128) <= s[2] as u128 { return Err("NotATriangle"); }
    Ok(if a == b && b == c { "equilateral" } else if a == b || b == c || a == c { "isosceles" } else { "scalene" }.to_string())
}
