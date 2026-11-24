pub fn max_list(xs: Vec<i32>) -> Result<i32, &'static str> { xs.into_iter().max().ok_or("EmptyList") }
