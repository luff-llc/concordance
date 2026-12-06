#[test]
fn concordance_journeys_pass() {
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_concordance"))
        .args(["chain", "run", "tests/chains"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .status()
        .expect("run chains");
    assert!(status.success());
}
