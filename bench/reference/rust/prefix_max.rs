pub fn prefix_max(xs: Vec<i64>) -> Vec<i64> {
    let mut out: Vec<i64> = Vec::with_capacity(xs.len());
    for x in xs {
        let best = match out.last() { Some(&b) if b > x => b, _ => x };
        out.push(best);
    }
    out
}
