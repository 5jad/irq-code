fn month_lengths(year: u32) -> [u32; 12] {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
}

pub fn day_of_year(year: u32, month: u32, day: u32) -> Result<u32, &'static str> {
    let lengths = month_lengths(year);
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || day < 1 || day > lengths[month as usize - 1] {
        return Err("InvalidDate");
    }
    Ok(lengths[..month as usize - 1].iter().sum::<u32>() + day)
}
