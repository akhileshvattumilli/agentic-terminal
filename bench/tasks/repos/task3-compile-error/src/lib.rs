/// Sums a slice of integers.
/// BUG (compile error): return type says i32 but the body returns a usize
/// (the `.len()` of the slice) instead of the actual sum. This is a real
/// type-mismatch compile error, not a logic bug.
pub fn sum(values: &[i32]) -> i32 {
    values.len()
}
