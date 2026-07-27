use cargo_test_fail_fixture::*;

#[test]
fn test_add_ok() { assert_eq!(add(2, 3), 5); }

#[test]
fn test_add_wrong_expectation() {
    // MARKER_EARLY: deliberately wrong expectation to produce a real failing assertion
    assert_eq!(add(2, 2), 5, "MARKER_EARLY expected 5 but add(2,2) is really 4");
}

#[test]
fn test_is_even_ok() { assert!(is_even(4)); }

#[test]
fn test_max_of_ok() { assert_eq!(max_of(3, 7), 7); }

#[test]
fn test_reverse_ok() { assert_eq!(reverse("abc"), "cba"); }

#[test]
fn test_word_count_wrong() {
    // MARKER_LATE: deliberately wrong expectation
    assert_eq!(word_count("the quick brown fox"), 5, "MARKER_LATE expected 5 words but there are really 4");
}
