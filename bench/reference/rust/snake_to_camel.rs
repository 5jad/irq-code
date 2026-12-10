pub fn snake_to_camel(s: &str) -> Result<String, &'static str> {
    let parts: Vec<&str> = s.split('_').collect();
    let valid = |p: &&str| !p.is_empty() && p.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
    if !parts.iter().all(valid) {
        return Err("InvalidName");
    }
    let mut out = parts[0].to_string();
    for p in &parts[1..] {
        out.push(p.as_bytes()[0].to_ascii_uppercase() as char);
        out.push_str(&p[1..]);
    }
    Ok(out)
}
