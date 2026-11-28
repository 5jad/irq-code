pub fn abs_value(x: i32) -> Result<i32, &'static str> { x.checked_abs().ok_or("Overflow") }
