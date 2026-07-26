use std::collections::HashMap;

fn build_map() -> HashMap<String, i32> {
    let mut m = HashMap::new();
    m.insert("a".to_string(), 1);
    m.insert("b".to_string(), 2);
    return m;
}

fn needless_clone(v: &Vec<i32>) -> Vec<i32> {
    let x = v.clone();
    x
}

fn len_zero_check(v: &Vec<i32>) -> bool {
    v.len() == 0
}

fn single_match(x: Option<i32>) -> i32 {
    match x {
        Some(v) => v,
        None => 0,
    }
}

fn redundant_field_names(x: i32) -> (i32,) {
    let x = x;
    (x,)
}

fn main() {
    let m = build_map();
    for (k, v) in &m {
        println!("{}: {}", k, v);
    }
    let v = vec![1, 2, 3];
    let _ = needless_clone(&v);
    let _ = len_zero_check(&v);
    let _ = single_match(Some(5));
    let _ = redundant_field_names(3);
    let s: &str = &String::from("hello");
    println!("{}", s.to_string());
    let mut total = 0;
    for i in 0..v.len() {
        total += v[i];
    }
    println!("{}", total);
}
