use concordance::edit::{render, Style};
use serde_yaml::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "concordance-proposal-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).expect("test setup");
        fs::create_dir(root.join("catalog")).expect("test setup");
        let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/verification-fixtures");
        fs::write(root.join("catalog.toml"), "[platforms]\nweb='.'\nandroid='.'\nbrowser={root='.',inherits='web'}\n[report]\nbaseline='web'\ntarget='android'\n").expect("test setup");
        for file in fs::read_dir(sample.join("native")).expect("test setup") {
            let file = file.expect("test setup");
            fs::copy(file.path(), root.join(file.file_name())).expect("test setup");
        }
        let text = fs::read_to_string(sample.join("catalog/reader.yaml"))
            .expect("test setup")
            .replace("    ios:", "    web:");
        let mut doc: Value = serde_yaml::from_str(&text).expect("test setup");
        fs::write(
            root.join("catalog/reader.yaml"),
            render(&doc, Style::Json, "\n").expect("test setup"),
        )
        .expect("test setup");
        doc[0]["id"] = Value::String("shelf.open-list".into());
        doc[0]["platforms"]
            .as_mapping_mut()
            .expect("test setup")
            .remove("android");
        fs::write(
            root.join("catalog/shelf.yaml"),
            render(&doc, Style::Yaml, "\n").expect("test setup"),
        )
        .expect("test setup");
        Self(root)
    }

    fn run(&self, edits: &str, extra: &[&str]) -> Output {
        let plan = self.0.join("proposal.toml");
        fs::write(&plan, format!("version=1\n{edits}")).expect("test setup");
        Command::new(env!("CARGO_BIN_EXE_concordance"))
            .arg("propose")
            .arg(&self.0)
            .arg(&plan)
            .args(extra)
            .output()
            .expect("test setup")
    }
    fn file(&self, name: &str) -> String {
        fs::read_to_string(self.0.join("catalog").join(name)).expect("test setup")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn one_applyable_patch_validates_the_final_state_and_preserves_evidence() {
    let fixture = Fixture::new();
    let before = fixture.file("reader.yaml");
    let shelf = fixture.file("shelf.yaml");
    // The intermediate missing status conflicts with an independent review. The
    // complete proposal restores its attested status before the candidate is validated.
    let plan = r#"
[[edit]]
target="reader.open-book"
platform="web"
set={status="missing"}
[[edit]]
target="reader.open-book"
platform="web"
set={status="implemented", notes="Checked layout"}
[[edit]]
target="shelf.open-list"
platform="android"
set={status="partial", gap="Needs a reader", source=["Reader.kt"]}
"#;
    let preview = fixture.run(plan, &[]);
    assert!(
        preview.status.success(),
        "{}",
        String::from_utf8_lossy(&preview.stderr)
    );
    assert_eq!(before, fixture.file("reader.yaml"));
    assert_eq!(shelf, fixture.file("shelf.yaml"));
    let diff = String::from_utf8(preview.stdout).expect("test setup");
    assert_eq!(diff.matches("--- a/catalog/").count(), 2);
    assert!(!diff.contains("+      \"verification\""));
    fs::write(fixture.0.join("proposal.patch"), diff).expect("test setup");
    assert!(Command::new("git")
        .args(["apply", "proposal.patch"])
        .current_dir(&fixture.0)
        .status()
        .expect("test setup")
        .success());
    let previous: Value = serde_yaml::from_str(&before).expect("test setup");
    let next: Value = serde_yaml::from_str(&fixture.file("reader.yaml")).expect("test setup");
    for platform in ["android", "web"] {
        assert_eq!(
            previous[0]["platforms"][platform]["verification"],
            next[0]["platforms"][platform]["verification"]
        );
    }
    assert_eq!(
        next[0]["platforms"]["web"]["notes"].as_str(),
        Some("Checked layout")
    );
    let rerun = fixture.run(plan, &[]);
    assert!(rerun.status.success());
    assert!(rerun.stdout.is_empty());
}

#[test]
fn invalid_later_edit_emits_no_partial_patch_and_keeps_files_intact() {
    let fixture = Fixture::new();
    let before = fixture.file("reader.yaml");
    let shelf = fixture.file("shelf.yaml");
    for (platform, edit, reason) in [
        ("web", "set={verification={by='myself'}}", "cannot edit"),
        ("web", "clear=['verification']", "cannot edit"),
        (
            "web",
            "set={source=['Missing.swift']}",
            "independently recorded",
        ),
        (
            "browser",
            "set={status='partial'}",
            "independently recorded",
        ),
        (
            "android",
            "set={status='implemented', source=['Missing.kt']}",
            "missing evidence",
        ),
        (
            "android",
            "set={status='partial', blocked_by=['unregistered']}",
            "unregistered",
        ),
    ] {
        let target = if platform == "android" {
            "shelf.open-list"
        } else {
            "reader.open-book"
        };
        let plan=format!("[[edit]]\ntarget='reader.open-book'\nplatform='android'\nset={{notes='Draft'}}\n[[edit]]\ntarget='{target}'\nplatform='{platform}'\n{edit}");
        let out = fixture.run(&plan, &[]);
        assert!(!out.status.success() && out.stdout.is_empty());
        let error = String::from_utf8_lossy(&out.stderr);
        assert!(error.contains(reason), "{reason}: {error}");
        assert_eq!(before, fixture.file("reader.yaml"));
        assert_eq!(shelf, fixture.file("shelf.yaml"));
    }
}

#[test]
fn commented_files_require_explicit_formatting_consent_only_for_actual_changes() {
    let fixture = Fixture::new();
    let commented = format!("# keep this comment\n{}", fixture.file("shelf.yaml"));
    fs::write(fixture.0.join("catalog/shelf.yaml"), &commented).expect("test setup");
    let set = "[[edit]]\ntarget='shelf.open-list'\nplatform='web'\nset={notes='Updated'}";
    let no_op = fixture.run(&set.replace("notes='Updated'", "status='implemented'"), &[]);
    assert!(no_op.status.success() && no_op.stdout.is_empty());
    let refused = fixture.run(set, &[]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("--allow-reformat"));
    let preview = fixture.run(set, &["--allow-reformat"]);
    assert!(preview.status.success());
    assert!(String::from_utf8_lossy(&preview.stdout).contains("-# keep this comment"));
    assert_eq!(commented, fixture.file("shelf.yaml"));
}

#[test]
fn proposal_can_update_detail_and_surface_tracking_without_replacing_the_parent_proof() {
    let fixture = Fixture::new();
    let cfg = fixture.0.join("catalog.toml");
    let mut config = fs::read_to_string(&cfg).expect("test setup");
    config.push_str("\n[surfaces.reader]\ntitle='Reader'\nplatforms=['android','web','browser']\n");
    fs::write(cfg, config).expect("test setup");
    let mut area: Value = serde_yaml::from_str(&fixture.file("reader.yaml")).expect("test setup");
    area[0]["details"] = serde_yaml::from_str(
        "[{id: title-copy, kind: copy, spec: {text: Reader title, copy: {text: Open}}}]",
    )
    .expect("test setup");
    area[0]["surfaces"] = serde_yaml::from_str("[reader]").expect("test setup");
    // A surface has its own review. Changing tracking on it must not remove that review.
    let reviewed = area[0]["platforms"]["android"].clone();
    area[0]["platforms"]["android"]["surfaces"] =
        serde_yaml::to_value(std::collections::BTreeMap::from([("reader", reviewed)]))
            .expect("test setup");
    fs::write(
        fixture.0.join("catalog/reader.yaml"),
        render(&area, Style::Json, "\n").expect("test setup"),
    )
    .expect("test setup");
    let plan = "[[edit]]\ntarget='reader.open-book#title-copy'\nplatform='web'\nset={status='missing',gap='Write the title'}\n[[edit]]\ntarget='reader.open-book@reader'\nplatform='android'\nset={notes='Reviewed navigation'}";
    let preview = fixture.run(plan, &[]);
    assert!(
        preview.status.success(),
        "{}",
        String::from_utf8_lossy(&preview.stderr)
    );
    let patch = String::from_utf8(preview.stdout).expect("test setup");
    assert!(patch.contains("Write the title") && patch.contains("Reviewed navigation"));
    let altered = fixture.run(
        &plan.replace("notes='Reviewed navigation'", "status='partial'"),
        &[],
    );
    assert!(!altered.status.success() && altered.stdout.is_empty());
    assert!(String::from_utf8_lossy(&altered.stderr).contains("reader.open-book@reader (android)"));
}
