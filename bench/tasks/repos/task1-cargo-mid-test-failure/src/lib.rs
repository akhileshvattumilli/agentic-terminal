pub fn identity(n: i32) -> i32 { n }

/// Returns true if `s` is a palindrome, ignoring letter case.
/// BUG: does not lowercase before comparing, so mixed-case palindromes
/// like "Racecar" are wrongly reported as non-palindromes.
pub fn is_palindrome_ignore_case(s: &str) -> bool {
    s.chars().eq(s.chars().rev())
}
