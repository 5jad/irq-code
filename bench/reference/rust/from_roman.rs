fn value(c: char) -> Option<u32> {
    Some(match c { 'I' => 1, 'V' => 5, 'X' => 10, 'L' => 50, 'C' => 100, 'D' => 500, 'M' => 1000, _ => return None })
}

fn canonical(mut n: u32) -> String {
    let table = [(1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"),
                 (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")];
    let mut out = String::new();
    for (v, letters) in table {
        while n >= v {
            out.push_str(letters);
            n -= v;
        }
    }
    out
}

pub fn from_roman(s: &str) -> Result<u32, &'static str> {
    let values: Option<Vec<u32>> = s.chars().map(value).collect();
    let values = values.ok_or("InvalidRoman")?;
    if values.is_empty() || values.len() > 20 {
        return Err("InvalidRoman");
    }
    let mut total: i64 = 0;
    for (i, &v) in values.iter().enumerate() {
        if i + 1 < values.len() && values[i + 1] > v { total -= v as i64 } else { total += v as i64 }
    }
    if !(1..=3999).contains(&total) || canonical(total as u32) != s {
        return Err("InvalidRoman");
    }
    Ok(total as u32)
}
