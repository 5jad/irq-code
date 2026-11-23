pub fn grade(s: u32) -> Result<String, &'static str> {
    Ok(match s { 101.. => return Err("InvalidScore"), 90.. => "A", 80.. => "B", 70.. => "C", 60.. => "D", _ => "F" }.to_string())
}
