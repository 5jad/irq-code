pub fn count_inversions(xs: Vec<i32>) -> u64 {
    let mut count = 0u64;
    for i in 0..xs.len() {
        for j in i + 1..xs.len() {
            if xs[i] > xs[j] {
                count += 1;
            }
        }
    }
    count
}
