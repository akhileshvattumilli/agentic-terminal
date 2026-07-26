pub fn add(a: i32, b: i32) -> i32 { a + b }
pub fn word_count(s: &str) -> usize { s.split_whitespace().count() }
pub fn is_even(n: i32) -> bool { n % 2 == 0 }
pub fn reverse(s: &str) -> String { s.chars().rev().collect() }
pub fn max_of(a: i32, b: i32) -> i32 { if a > b { a } else { b } }
