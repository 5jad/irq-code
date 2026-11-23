pub fn is_palindrome_number(n: u64) -> bool { let s = n.to_string(); s.chars().rev().collect::<String>() == s }
