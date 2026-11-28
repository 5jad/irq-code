pub fn clamp(x: i32, low: i32, high: i32) -> Result<i32, &'static str> { if low > high { Err("InvalidRange") } else { Ok(x.max(low).min(high)) } }
