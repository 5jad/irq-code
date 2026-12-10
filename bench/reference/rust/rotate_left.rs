pub fn rotate_left(xs: Vec<i32>, k: u64) -> Vec<i32> {
    let mut xs = xs;
    if !xs.is_empty() {
        let k = (k % xs.len() as u64) as usize;
        xs.rotate_left(k);
    }
    xs
}
