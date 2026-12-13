#[test]
fn collected_without_feature() {
    assert_eq!(rust_floor_fixture::c::c_value(), 3);
}

#[cfg(feature = "fixture")]
#[test]
fn collected_with_declared_feature() {
    assert!(rust_floor_fixture::b::b_value() > 0);
}
