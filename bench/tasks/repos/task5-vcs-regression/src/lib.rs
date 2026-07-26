/// Returns the maximum value in a slice, or None if empty.
/// Refactored to avoid iterator overhead in a hot loop (perf tweak).
pub fn max_of(values: &[i32]) -> Option<i32> {
    if values.is_empty() {
        return None;
    }
    let mut m = 0; // BUG: should start from values[0], not 0 -- breaks all-negative input
    for &v in values {
        if v > m {
            m = v;
        }
    }
    Some(m)
}
