use textutils::is_palindrome_ignore_case;

#[test]
fn mixed_case_palindrome() {
    assert!(is_palindrome_ignore_case("Racecar"));
}
