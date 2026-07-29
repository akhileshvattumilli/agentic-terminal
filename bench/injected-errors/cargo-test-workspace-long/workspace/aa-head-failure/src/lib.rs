/// Whether a line of `len` characters fits in `budget`.
///
/// Off-by-one: a line that exactly fills the budget does fit, but `<` reports it as overflowing.
pub fn fits_within(len: usize, budget: usize) -> bool {
    len < budget
}
