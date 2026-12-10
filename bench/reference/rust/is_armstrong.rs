pub fn is_armstrong(n: u64) -> bool {
    let digits: Vec<u32> = n.to_string().chars().map(|c| c.to_digit(10).unwrap()).collect();
    let k = digits.len() as u32;
    let total: u128 = digits.iter().map(|&d| (d as u128).pow(k)).sum();
    total == n as u128
}
