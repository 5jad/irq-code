// ---------------------------------------------------------------- dec runtime
//
// `dec`: exact decimals for money and rates. A value is an i128 count of
// millionths (6 decimal places), at most 10^20 in either direction, so a
// product's parts never overflow before the result does. `*` and `/` round
// half to even (banker's rounding); anything past the range is `None`, which
// the caller turns into the `Overflow` trap. One file, used twice like
// html_runtime.rs: compiled programs carry its text and the reference
// interpreter compiles it, so both compute exactly alike. Plain Rust for
// editions 2015, 2021 and 2024, without `use` lines.

/// Millionths in one unit.
#[allow(dead_code)]
pub const __RT_DEC_SCALE: i128 = 1_000_000;

/// The largest magnitude, in millionths: 10^20 units.
#[allow(dead_code)]
pub const __RT_DEC_MAX: i128 = 100_000_000_000_000_000_000_000_000;

#[allow(dead_code)]
fn __rt_dec_fit(v: i128) -> Option<i128> {
    if v.abs() <= __RT_DEC_MAX {
        Some(v)
    } else {
        None
    }
}

/// `n / d` rounded half to even (`d` > 0).
#[allow(dead_code)]
fn __rt_dec_div_round(n: i128, d: i128) -> i128 {
    let q = n.div_euclid(d);
    let r = n.rem_euclid(d);
    let twice = r * 2;
    if twice > d || (twice == d && q % 2 != 0) {
        q + 1
    } else {
        q
    }
}

#[allow(dead_code)]
pub fn __rt_dec_add(a: i128, b: i128) -> Option<i128> {
    __rt_dec_fit(a.checked_add(b)?)
}

#[allow(dead_code)]
pub fn __rt_dec_sub(a: i128, b: i128) -> Option<i128> {
    __rt_dec_fit(a.checked_sub(b)?)
}

/// `a * b`, rounded to 6 places. `a` is split into whole units and
/// millionths so the product never overflows before the result does.
#[allow(dead_code)]
pub fn __rt_dec_mul(a: i128, b: i128) -> Option<i128> {
    let whole = a / __RT_DEC_SCALE;
    let part = a % __RT_DEC_SCALE;
    let big = whole.checked_mul(b)?;
    let small = __rt_dec_div_round(part * b, __RT_DEC_SCALE);
    __rt_dec_fit(big.checked_add(small)?)
}

/// `a / b`, rounded to 6 places; `None` also when `b` is zero (the caller
/// checks zero first, to trap with `DivisionByZero`).
#[allow(dead_code)]
pub fn __rt_dec_div(a: i128, b: i128) -> Option<i128> {
    if b == 0 {
        return None;
    }
    let (n, d) = if b < 0 { (-a, -b) } else { (a, b) };
    __rt_dec_fit(__rt_dec_div_round(n.checked_mul(__RT_DEC_SCALE)?, d))
}

/// An integer as a `dec` (any IRQ integer fits).
#[allow(dead_code)]
pub fn __rt_dec_from_int(n: i128) -> i128 {
    n * __RT_DEC_SCALE
}

/// The whole part, toward zero.
#[allow(dead_code)]
pub fn __rt_dec_int_part(v: i128) -> i128 {
    v / __RT_DEC_SCALE
}

/// Rounded half to even to `places` (0-6) decimal places.
#[allow(dead_code)]
pub fn __rt_dec_round(v: i128, places: u32) -> i128 {
    let places = if places > 6 { 6 } else { places };
    let step = 10i128.pow(6 - places);
    __rt_dec_div_round(v, step) * step
}

/// The shortest exact text: `12.5`, `-0.25`, `3`.
#[allow(dead_code)]
pub fn __rt_dec_to_str(v: i128) -> String {
    let sign = if v < 0 { "-" } else { "" };
    let a = v.abs();
    let whole = a / __RT_DEC_SCALE;
    let part = a % __RT_DEC_SCALE;
    if part == 0 {
        return format!("{}{}", sign, whole);
    }
    let digits = format!("{:06}", part);
    format!("{}{}.{}", sign, whole, digits.trim_end_matches('0'))
}

/// Rounded to `places` and written with exactly that many decimals: `12.50`.
#[allow(dead_code)]
pub fn __rt_dec_format(v: i128, places: u32) -> String {
    let places = if places > 6 { 6 } else { places };
    let r = __rt_dec_round(v, places);
    let sign = if r < 0 { "-" } else { "" };
    let a = r.abs();
    let whole = a / __RT_DEC_SCALE;
    if places == 0 {
        return format!("{}{}", sign, whole);
    }
    let digits = format!("{:06}", a % __RT_DEC_SCALE);
    format!("{}{}.{}", sign, whole, &digits[..places as usize])
}

/// `12`, `-0.5`, `3.141593`: an optional `-`, digits, and at most 6 decimals
/// after a `.`. No `+`, no exponent, no spaces.
#[allow(dead_code)]
pub fn __rt_dec_parse(text: &str) -> Option<i128> {
    let (negative, rest) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let (whole, part) = match rest.split_once('.') {
        Some((w, p)) => (w, Some(p)),
        None => (rest, None),
    };
    if whole.is_empty() || whole.len() > 21 || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut v: i128 = whole.parse::<i128>().ok()? * __RT_DEC_SCALE;
    if let Some(part) = part {
        if part.is_empty() || part.len() > 6 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let padded = format!("{:0<6}", part);
        v += padded.parse::<i128>().ok()?;
    }
    __rt_dec_fit(if negative { -v } else { v })
}
