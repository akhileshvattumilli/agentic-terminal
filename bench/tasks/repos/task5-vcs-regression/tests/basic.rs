use task5_vcs_regression::max_of;

#[test]
fn empty_is_none() {
    assert_eq!(max_of(&[]), None);
}

#[test]
fn finds_max() {
    assert_eq!(max_of(&[3, 7, 2, 9, 4]), Some(9));
}

#[test]
fn single_element() {
    assert_eq!(max_of(&[5]), Some(5));
}

#[test]
fn all_negative() {
    assert_eq!(max_of(&[-3, -7, -1]), Some(-1));
}
