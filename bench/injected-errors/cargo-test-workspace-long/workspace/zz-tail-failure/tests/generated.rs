use zz_tail_failure::sum_to;

// Two of these pass with the bug present: the empty case is genuinely 0 either way, and dropping
// the last term does not break monotonicity.

#[test]
fn an_empty_range_sums_to_zero() {
    assert_eq!(sum_to(0), 0);
}

#[test]
fn the_sum_is_monotonic() {
    assert!(sum_to(5) >= sum_to(4));
}

// `assert_eq!` rather than `assert!` on purpose: this is the one marker in the fixture that
// carries expected-vs-actual VALUES, so a shaping bug that keeps the test name but cuts the value
// lines is visible here and nowhere else.
#[test]
fn the_sum_to_four_is_ten() {
    assert_eq!(sum_to(4), 10);
}
