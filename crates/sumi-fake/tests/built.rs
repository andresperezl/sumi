//! Having this test makes `cargo test --workspace` build the `sumi-fake` program the other tests start.

#[test]
fn the_fake_program_is_built_next_to_the_tests() {
    let out = std::process::Command::new(sumi_fake::binary())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(99));
}
