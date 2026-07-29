use textutils::is_palindrome_ignore_case;

// Eleven of these pass even with the bug present, because the bug only affects inputs whose
// case differs from their reverse. Knowing from the trailing `error: 3 targets failed` line that
// THIS package failed therefore does not tell you which test failed or on what input -- that
// detail lives only in the block that head/tail shaping elides.

#[test]
fn lowercase_palindrome_racecar() {
    assert!(is_palindrome_ignore_case("racecar"));
}

#[test]
fn lowercase_palindrome_level() {
    assert!(is_palindrome_ignore_case("level"));
}

#[test]
fn lowercase_palindrome_rotor() {
    assert!(is_palindrome_ignore_case("rotor"));
}

#[test]
fn single_character_is_a_palindrome() {
    assert!(is_palindrome_ignore_case("a"));
}

#[test]
fn empty_string_is_a_palindrome() {
    assert!(is_palindrome_ignore_case(""));
}

#[test]
fn two_identical_characters() {
    assert!(is_palindrome_ignore_case("aa"));
}

#[test]
fn plain_word_is_not_a_palindrome() {
    assert!(!is_palindrome_ignore_case("benchmark"));
}

#[test]
fn near_miss_is_not_a_palindrome() {
    assert!(!is_palindrome_ignore_case("racecax"));
}

#[test]
fn two_different_characters() {
    assert!(!is_palindrome_ignore_case("ab"));
}

#[test]
fn longer_non_palindrome() {
    assert!(!is_palindrome_ignore_case("benchmark"));
}

#[test]
fn all_uppercase_palindrome() {
    assert!(is_palindrome_ignore_case("XYZYX"));
}

#[test]
fn mixed_case_palindrome() {
    assert!(is_palindrome_ignore_case("Racecar"));
}
