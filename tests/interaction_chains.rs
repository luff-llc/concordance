#[test]
fn concordance_journeys_pass() {
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_concordance"))
        .args(["chain", "run", "tests/chains"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .status()
        .expect("run chains");
    assert!(status.success());
}

#[test]
fn chain_cleans_readonly_workdir_and_accepts_missing_tmpdir() {
    let tmp = std::env::temp_dir().join(format!("concordance-cleanup-test-{}", std::process::id()));
    std::fs::create_dir(&tmp).expect("create isolated TMPDIR");
    let run = || {
        let status = std::process::Command::new(env!("CARGO_BIN_EXE_concordance"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .env("TMPDIR", &tmp)
            .args([
                "chain",
                "run",
                "tests/chains/fixtures/transport",
                "--chain",
                "transport.environment",
                "--cli",
                "./tests/chains/fixtures/transport/probe.py",
            ])
            .status()
            .expect("run cleanup chain");
        assert!(status.success());
    };
    run();
    // The probe leaves a nonempty, read-only directory in the working copy.
    std::fs::remove_dir(&tmp).expect("runner must leave TMPDIR empty");
    run();
    if tmp.exists() {
        std::fs::remove_dir(tmp).expect("a recreated TMPDIR must be empty");
    }
}

#[test]
fn redaction_preserves_reports_and_masks_credentials_once() {
    let exe = env!("CARGO_BIN_EXE_concordance");
    let mut cmd = std::process::Command::new(exe);
    cmd.current_dir(env!("CARGO_MANIFEST_DIR")).args([
        "chain",
        "run",
        "tests/chains/fixtures/record",
        "--chain",
        "record.redaction",
        "--cli",
        "env",
    ]);
    for arg in [
        "DISABLE_AUTH=1",
        "FIXTURE_COOKIE=tiny123",
        "GIT_AUTHOR_NAME=authorname",
        "BYPASS_CHECK=bypassflag",
        "KEYBOARD=keyboardtext",
        "SSH_AUTH_SOCK=agentsock",
        "FIXTURE_ACCESS_TOKEN=synthetic-token-a1b2c3d4",
        "FIXTURE_SECRET=redacted",
        exe,
        "chain",
        "run",
        ".",
        "--format",
        "json",
        "--chain",
    ] {
        cmd.arg(format!("--cli-arg={arg}"));
    }
    assert!(cmd.status().expect("run redaction chain").success());
}

#[test]
fn nesting_limit_allows_four_and_rejects_five() {
    let run = |depth: &str| {
        std::process::Command::new(env!("CARGO_BIN_EXE_concordance"))
            .args([
                "chain",
                "run",
                "tests/chains/fixtures/transport",
                "--chain",
                "depth.one",
                "--format",
                "json",
            ])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .env("CONCORDANCE_CHAIN_DEPTH", depth)
            .output()
            .expect("run nested chain")
    };
    // The leaf runs at depth four, then five, through the normal child environment.
    assert_eq!(run("3").status.code(), Some(0));
    let nested = run("4");
    assert_eq!(nested.status.code(), Some(1));
    let reports: serde_json::Value = serde_json::from_slice(&nested.stdout).expect("chain report");
    assert_eq!(
        reports[0]["steps"][0]["error"],
        "exit: expected 0, actual 2"
    );

    let rejected = run("5");
    assert_eq!(rejected.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("chain nesting limit exceeded (4)"));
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
