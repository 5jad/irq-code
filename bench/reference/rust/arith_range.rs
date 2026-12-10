pub fn arith_range(start: i64, stop: i64, step: i64) -> Result<Vec<i64>, &'static str> {
    if step == 0 {
        return Err("InvalidStep");
    }
    let (start, stop, step) = (start as i128, stop as i128, step as i128);
    let count = if step > 0 {
        if stop > start { (stop - start + step - 1) / step } else { 0 }
    } else if start > stop {
        (start - stop - step - 1) / -step
    } else {
        0
    };
    if count > 10000 {
        return Err("TooLong");
    }
    Ok((0..count).map(|k| (start + k * step) as i64).collect())
}
