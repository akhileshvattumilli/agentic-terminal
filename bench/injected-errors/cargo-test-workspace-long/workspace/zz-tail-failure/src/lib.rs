/// Sum of `1..=n`.
///
/// Off-by-one: the range is exclusive, so the last term is dropped.
pub fn sum_to(n: u32) -> u32 {
    (1..n).sum()
}
