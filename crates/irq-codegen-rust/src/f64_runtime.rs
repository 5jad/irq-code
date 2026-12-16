// ---------------------------------------------------------------- f64 runtime
//
// `f64`: binary floating point for science and statistics, always finite.
// Every result goes through `__rt_f64_fin`: an infinity or NaN is `None`
// (the caller traps with `Overflow`, or answers `err(InvalidNumber)` where the
// built-in can fail), and `-0.0` becomes `0.0`, so equal values print alike
// and compare equal bit for bit. One file, used twice like dec_runtime.rs:
// compiled programs carry its text and the reference interpreter compiles it.
// Plain Rust for editions 2015, 2021 and 2024, without `use` lines.

/// `v` if finite, with `-0.0` as `0.0`.
#[allow(dead_code)]
#[inline(always)]
pub fn __rt_f64_fin(v: f64) -> Option<f64> {
    if v.is_finite() {
        // Adding `0.0` turns `-0.0` into `0.0` and leaves every other finite
        // value as it is, without a branch.
        Some(v + 0.0)
    } else {
        None
    }
}

/// A `dec` (in millionths) as the nearest `f64`.
#[allow(dead_code)]
pub fn __rt_f64_from_dec(millionths: i128) -> f64 {
    let sign = if millionths < 0 { "-" } else { "" };
    let a = millionths.abs();
    let text = format!("{}{}.{:06}", sign, a / 1_000_000, a % 1_000_000);
    let v: f64 = text.parse().unwrap_or(0.0);
    if v == 0.0 {
        0.0
    } else {
        v
    }
}

/// An integer as the nearest `f64`.
#[allow(dead_code)]
pub fn __rt_f64_from_int(n: i128) -> f64 {
    n as f64
}

/// The integer part, toward zero (the caller checks the range).
#[allow(dead_code)]
pub fn __rt_f64_to_int(v: f64) -> i128 {
    v.trunc() as i128
}

/// The shortest text that reads back as the same value: `1.0`, `0.1`,
/// `-2.5`, `1e21`, `1e-7`.
#[allow(dead_code)]
pub fn __rt_f64_to_str(v: f64) -> String {
    format!("{:?}", v)
}

/// Rounded half away from zero to `places` (0-17) decimals, written with
/// exactly that many: `3.14`. Never `-0.00`.
#[allow(dead_code)]
pub fn __rt_f64_format(v: f64, places: u32) -> String {
    let places = if places > 17 { 17 } else { places } as usize;
    let text = format!("{:.*}", places, v);
    match text.strip_prefix('-') {
        Some(rest) if rest.bytes().all(|b| b == b'0' || b == b'.') => rest.to_string(),
        _ => text,
    }
}

/// Decimal text with an optional sign, `.` and exponent: `2.5`, `-1e-9`.
/// No spaces, no `inf` or `NaN`.
#[allow(dead_code)]
pub fn __rt_f64_parse(text: &str) -> Option<f64> {
    if !text
        .bytes()
        .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-' || b == b'+' || b == b'e' || b == b'E')
        || !text.bytes().any(|b| b.is_ascii_digit())
    {
        return None;
    }
    __rt_f64_fin(text.parse().ok()?)
}

/// `a ** b`; `None` outside the domain or past the range.
#[allow(dead_code)]
pub fn __rt_f64_pow(a: f64, b: f64) -> Option<f64> {
    __rt_f64_fin(a.powf(b))
}

/// The square root; `None` below zero.
#[allow(dead_code)]
pub fn __rt_f64_sqrt(v: f64) -> Option<f64> {
    if v < 0.0 {
        None
    } else {
        __rt_f64_fin(v.sqrt())
    }
}

/// The natural (`ten` false) or base-10 logarithm; `None` at or below zero.
#[allow(dead_code)]
pub fn __rt_f64_log(v: f64, ten: bool) -> Option<f64> {
    if v <= 0.0 {
        None
    } else if ten {
        __rt_f64_fin(v.log10())
    } else {
        __rt_f64_fin(v.ln())
    }
}
