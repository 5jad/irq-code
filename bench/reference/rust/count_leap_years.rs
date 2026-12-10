pub fn count_leap_years(first: u32, last: u32) -> Result<u32, &'static str> {
    if first > last {
        return Err("InvalidRange");
    }
    // Leap years in 0..=y (year 0 is a leap year).
    let upto = |y: u32| y / 4 - y / 100 + y / 400 + 1;
    Ok(if first == 0 { upto(last) } else { upto(last) - upto(first - 1) })
}
