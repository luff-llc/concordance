use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NUMBER: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "concordance-rollout-{}-{}",
            std::process::id(),
            NUMBER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).expect("test setup");
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_concordance"))
        .args(args)
        .output()
        .expect("test setup")
}

fn fixture() -> &'static str {
    concat!(env!("CARGO_MANIFEST_DIR"), "/tests/verification-fixtures")
}

fn blank(dir: &Path) {
    fs::write(
        dir.join("catalog.toml"),
        "[platforms]\nios = '.'\nandroid = '.'\nweb = '.'\n",
    )
    .expect("test setup");
}

#[test]
fn a_blank_baseline_produces_inventory_guidance_and_leaves_validation_unchanged() {
    let temp = Scratch::new();
    blank(&temp.0);
    let dir = temp.0.to_str().expect("test setup");
    // A bare config, a newly initialized empty directory and an explicit empty catalog
    // sequence all represent useful starting points for planning.
    for step in 0..3 {
        if step == 1 {
            fs::create_dir(temp.0.join("catalog")).expect("test setup");
        }
        if step == 2 {
            fs::write(temp.0.join("catalog/blank.yaml"), "[]").expect("test setup");
        }
        let out = cli(&[
            "rollout",
            fixture(),
            dir,
            "--platform",
            "android,web",
            "--json",
        ]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let doc: Value = serde_json::from_slice(&out.stdout).expect("test setup");
        let inventory = cli(&["inventory", dir, "--platform", "ios", "--uncatalogued"]);
        assert!(
            inventory.status.success(),
            "{}",
            String::from_utf8_lossy(&inventory.stderr)
        );
        let app = &doc["catalogs"][1];
        assert_eq!(app["behaviors"], 0);
        assert!(app["inventory_guidance"]
            .as_str()
            .expect("test setup")
            .contains("inventory"));
        assert_eq!(app["targets"].as_array().expect("test setup").len(), 2);
        assert_eq!(
            doc["catalogs"][0]["targets"][0]["independently_verified"],
            1
        );
        let web = &doc["catalogs"][0]["targets"][1];
        assert_eq!(web["platform_configured"], false);
        assert_eq!(web["uncovered"], 1);
        assert_eq!(web["packaging"], serde_json::json!([]));
    }
    assert!(!cli(&["validate", dir]).status.success());
    fs::write(temp.0.join("catalog/blank.yaml"), "not: a-list").expect("test setup");
    assert!(!cli(&["rollout", dir, "--platform", "android"])
        .status
        .success());
}

#[test]
fn package_evidence_does_not_imply_deployment_or_a_completed_join() {
    let temp = Scratch::new();
    let file = temp.0.join("receipts.toml");
    fs::write(
        &file,
        r#"
version = 1
[[packaging]]
catalog = "verification-fixtures"
target = "android"
artifact = "reader.apk"
release = "1.0-beta"
status = "confirmed"
evidence = ["Synthetic CI receipt 42"]
[[prerequisites]]
catalog = "verification-fixtures"
target = "android"
behavior = "reader.open-book"
provider_app = "example-library"
provider_platform = "ios"
required_grant = "documents.read"
status = "pending"
"#,
    )
    .expect("test setup");
    let args = [
        "rollout",
        fixture(),
        "--platform",
        "ios",
        "--platform",
        "android",
        "--evidence",
        file.to_str().expect("test setup"),
    ];
    let mut json_args = args.to_vec();
    json_args.push("--json");
    let out = cli(&json_args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: Value = serde_json::from_slice(&out.stdout).expect("test setup");
    let targets = &doc["catalogs"][0]["targets"];
    assert_eq!(targets[0]["prerequisites"], serde_json::json!([]));
    assert_eq!(targets[1]["packaging"][0]["status"], "confirmed");
    assert_eq!(targets[1]["deployment"], serde_json::json!([]));
    assert_eq!(targets[1]["prerequisites"][0]["provider_platform"], "ios");
    let single = cli(&[
        "rollout",
        fixture(),
        "--platform",
        "ios",
        "--evidence",
        file.to_str().expect("test setup"),
        "--json",
    ]);
    assert!(single.status.success());
    let narrowed: Value = serde_json::from_slice(&single.stdout).expect("test setup");
    assert_eq!(
        narrowed["catalogs"][0]["targets"],
        serde_json::json!([targets[0]])
    );
    let text = cli(&args);
    assert!(text.status.success());
    let text = String::from_utf8(text.stdout).expect("test setup");
    for expected in [
        "Packaged: confirmed",
        "Deployed: no receipt supplied",
        "example-library on ios grants documents.read",
    ] {
        assert!(text.contains(expected), "{text}");
    }
}
