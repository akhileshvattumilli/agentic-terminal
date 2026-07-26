/// BUG (clippy warning, denied under -D warnings): unneeded `return`.
fn double(n: i32) -> i32 {
    return n * 2;
}

fn main() {
    println!("{}", double(21));
}
