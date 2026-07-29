pub fn is_palindrome_ignore_case(s: &str) -> bool {
    s.chars().eq(s.chars().rev())
}
