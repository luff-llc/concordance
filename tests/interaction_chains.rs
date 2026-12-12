#[test]
fn concordance_journeys_pass() {
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_concordance"))
        .args(["chain", "run", "tests/chains"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .status()
        .expect("run chains");
    assert!(status.success());
}

// This verdict belongs to the Rust test process. A runner that discards every
// failed comparison must still fail the integration test.
#[test]
fn outside_judge_requires_failed_steps() {
    let fixtures =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/chains/fixtures/runner");
    for (catalog, id, args) in [
        (fixtures.clone(), "fixture.fail", vec![]),
        (
            fixtures.join("crash"),
            "crash.crashed",
            vec!["--cli", "./act.py"],
        ),
    ] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_concordance"))
            .args(["chain", "run", ".", "--chain", id, "--format", "json"])
            .args(args)
            .current_dir(catalog)
            .output()
            .expect("run failing fixture");
        assert_eq!(output.status.code(), Some(1), "{id} must exit 1");
        let runs: Vec<serde_json::Value> =
            serde_json::from_slice(&output.stdout).expect("JSON chain report");
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0]["chain"], id);
        assert_eq!(
            runs[0]["steps"][0]["passed"], false,
            "{id} must fail step 1"
        );
    }
}
