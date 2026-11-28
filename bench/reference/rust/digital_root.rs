pub fn digital_root(mut n: u64) -> u64 { while n >= 10 { let mut s = 0; while n > 0 { s += n % 10; n /= 10; } n = s; } n }
