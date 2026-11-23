pub fn fizzbuzz_word(n: u32) -> String { (if n % 15 == 0 { "FizzBuzz" } else if n % 3 == 0 { "Fizz" } else if n % 5 == 0 { "Buzz" } else { "Number" }).to_string() }
