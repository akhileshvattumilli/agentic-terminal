use aa_head_failure::fits_within;

// Two of these pass with the bug present — it only shows up on an exact fit.

#[test]
fn a_short_line_fits() {
    assert!(fits_within(10, 80));
}

#[test]
fn an_overlong_line_does_not_fit() {
    assert!(!fits_within(120, 80));
}

#[test]
fn an_exact_fit_is_allowed() {
    assert!(fits_within(80, 80));
}
