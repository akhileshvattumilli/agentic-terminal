use serde::{Serialize, Deserialize};
#[derive(Serialize, Deserialize)]
struct Point { x: i32, y: i32 }
fn main() {
    let p = Point { x: rand::random::<i32>() % 10, y: 2 };
    println!("{}", serde_json::to_string(&p).unwrap());
}
