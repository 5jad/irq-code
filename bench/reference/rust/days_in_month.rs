pub fn days_in_month(y: u32, m: u32) -> Result<u32, &'static str> {
    match m { 2 => Ok(if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) { 29 } else { 28 }), 4 | 6 | 9 | 11 => Ok(30), 1..=12 => Ok(31), _ => Err("InvalidMonth") }
}
