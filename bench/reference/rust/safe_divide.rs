pub fn safe_divide(a: i32, b: i32) -> Result<i32, &'static str> {
    if b == 0 { return Err("DivisionByZero"); }
    a.checked_div(b).ok_or("Overflow")
}
