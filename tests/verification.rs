//! "Verified" as a checkable rule: a verification record counts only when its verifier is not
//! the implementer, it pins an exact commit and it has captures or journeys. `validate` and
//! `gate` reject a record that breaks the rule, and `track` never calls it ready.

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const VALID: &str = "verification-fixtures";
const READER: &str = "catalog/reader.yaml";
const SHA: &str = "0123456789abcdef0123456789abcdef01234567";

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "concordance-verification-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        copy(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join(VALID),
            &dir,
        );
        Self(dir)
    }
    /// Replace exactly one line (`from`, matched whole and first occurrence) with `to`
    /// (`None` deletes it).
    fn mutate_line(&self, from: &str, to: Option<&str>) {
        let path = self.0.join(READER);
        let text = fs::read_to_string(&path).expect("read");
        let mut lines: Vec<&str> = text.lines().collect();
        let at = lines
            .iter()
            .position(|l| *l == from)
            .unwrap_or_else(|| panic!("no line {from:?}"));
        match to {
            Some(to) => lines[at] = to,
            None => {
                lines.remove(at);
            }
        }
        fs::write(&path, lines.join("\n") + "\n").expect("write");
    }
    fn cli(&self, command: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_concordance"))
            .arg(command)
            .arg(&self.0)
            .args(args)
            .output()
            .expect("run CLI")
    }
    /// `gate` over an empty range of a fresh repository holding the fixture, so only the
    /// catalog's own validity decides the exit code.
    fn gate(&self) -> Output {
        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(args)
                .current_dir(&self.0)
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {}", stderr(&out));
        };
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-qm", "fixture"]);
        self.cli(
            "gate",
            &["--platform", "ios", "--base", "HEAD", "--head", "HEAD"],
        )
    }
    fn track(&self, format: &str) -> (Output, String) {
        let path = self.0.join(format!("tracker-out.{format}"));
        let out = self.cli(
            "track",
            &["--format", format, "--out", path.to_str().expect("utf-8")],
        );
        (out, fs::read_to_string(&path).unwrap_or_default())
    }
    fn carried(&self) -> Value {
        let (out, text) = self.track("json");
        assert!(out.status.success(), "{}", stderr(&out));
        let view: Value = serde_json::from_str(&text).expect("JSON");
        view["releases"][0]["carries"][0].clone()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("mkdir");
    for item in fs::read_dir(from).expect("read_dir") {
        let item = item.expect("entry");
        let target = to.join(item.file_name());
        if item.file_type().expect("type").is_dir() {
            copy(&item.path(), &target);
        } else {
            fs::copy(item.path(), target).expect("copy");
        }
    }
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn valid_record_exits_zero_and_is_ready() {
    let f = Fixture::new("valid");
    let out = f.cli("validate", &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let carried = f.carried();
    assert_eq!(carried["ready"], true, "{carried}");
    assert!(carried.get("unverified").is_none(), "{carried}");
    let out = f.gate();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
}

#[test]
fn verifier_equal_to_author_exits_non_zero() {
    let f = Fixture::new("same-author");
    f.mutate_line("        by: agy", Some("        by: sol"));
    let out = f.cli("validate", &[]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(stderr(&out).contains("verifier must differ from implemented_by"));
    // Case and surrounding space do not make a different verifier.
    let f = Fixture::new("same-author-case");
    f.mutate_line("        by: agy", Some("        by: \" Sol \""));
    let out = f.cli("validate", &[]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(stderr(&out).contains("verifier must differ from implemented_by"));
    // Equal under Unicode case folding (ß is SS), so not independent.
    let f = Fixture::new("same-author-folded");
    f.mutate_line(
        "      implemented_by: sol",
        Some("      implemented_by: CHECK-SS"),
    );
    f.mutate_line("        by: agy", Some("        by: check-ß"));
    let out = f.cli("validate", &[]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(stderr(&out).contains("verifier must differ from implemented_by"));
    assert_ne!(f.gate().status.code(), Some(0), "gate");
    assert!(!f.track("json").0.status.success(), "track");
    assert!(concordance::schema::same_identity("Élodie", " élodie "));
    assert!(concordance::schema::same_identity("CHECK-SS", "check-ß"));
    assert!(concordance::schema::same_identity("Groß", "GROẞ"));
    assert!(!concordance::schema::same_identity("sol", "agy"));
}

/// Every one-line mutation that breaks the rule fails `validate`, and `track` reports the
/// platform as unverified rather than ready.
#[test]
fn one_line_mutations_of_a_valid_record_exit_non_zero() {
    let commit = format!("        commit: {SHA}");
    let journey = "        journeys: [ReaderTests.swift#ReaderTests.testOpen]";
    let cases: [(&str, &str, Option<&str>, &str); 11] = [
        (
            "verifier-is-author",
            "        by: agy",
            Some("        by: sol"),
            "verifier must differ from implemented_by",
        ),
        (
            "no-commit",
            &commit,
            None,
            "verification must pin the exact commit",
        ),
        (
            "no-evidence",
            journey,
            None,
            "verification needs at least one capture or journey",
        ),
        (
            "no-implementer",
            "      implemented_by: sol",
            None,
            "verification requires implemented_by",
        ),
        (
            "blank-verifier",
            "        by: agy",
            Some("        by: \" \""),
            "verification must name its verifier",
        ),
        (
            "blank-implementer",
            "      implemented_by: sol",
            Some("      implemented_by: \" \""),
            "verification requires implemented_by",
        ),
        (
            // `ſ` (long s) folds to `s`: the same verifier spelled differently.
            "verifier-is-author-folded",
            "        by: agy",
            Some("        by: \"ſol\""),
            "verifier must differ from implemented_by",
        ),
        (
            "blank-journey",
            journey,
            Some("        journeys: [\" \"]"),
            "verification evidence must not be blank",
        ),
        (
            "invisible-journey",
            journey,
            Some("        journeys: [\"\u{200B}\"]"),
            "verification evidence must not be blank",
        ),
        (
            "hangul-filler-journey",
            journey,
            Some("        journeys: [\"\u{3164}\"]"),
            "verification evidence must not be blank",
        ),
        (
            "abbreviated-commit",
            &commit,
            Some("        commit: 0123456"),
            "abbreviated commit is not an exact pin",
        ),
    ];
    for (name, from, to, message) in cases {
        let f = Fixture::new(name);
        f.mutate_line(from, to);
        let out = f.cli("validate", &[]);
        assert_eq!(out.status.code(), Some(1), "{name}: {}", stderr(&out));
        assert!(stderr(&out).contains(message), "{name}: {}", stderr(&out));
        let out = f.gate();
        assert_ne!(out.status.code(), Some(0), "{name}: gate");
        assert!(stderr(&out).contains(message), "{name}: {}", stderr(&out));
        // `track` refuses an invalid catalog, so the release is never shown ready.
        let (out, _) = f.track("json");
        assert!(!out.status.success(), "{name}: track");
    }
}

/// An abbreviated commit is not an exact pin: `validate` and `gate` reject it, and `track`
/// never shows the release ready.
#[test]
fn abbreviated_commit_exits_non_zero() {
    let f = Fixture::new("abbreviated");
    f.mutate_line(
        &format!("        commit: {SHA}"),
        Some("        commit: 0123456"),
    );
    let out = f.cli("validate", &[]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert!(stderr(&out).contains("abbreviated commit is not an exact pin"));
    assert_ne!(f.gate().status.code(), Some(0), "gate");
    let (out, _) = f.track("json");
    assert!(!out.status.success(), "track");
}

/// An implemented claim with no verification record is valid but never ready.
#[test]
fn implemented_without_verification_is_not_ready() {
    let f = Fixture::new("pending");
    let path = f.0.join(READER);
    let text = fs::read_to_string(&path).expect("read");
    let kept: Vec<&str> = text
        .lines()
        .filter(|l| !l.starts_with("        ") && *l != "      verification:")
        .collect();
    fs::write(&path, kept.join("\n") + "\n").expect("write");
    let out = f.cli("validate", &[]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let carried = f.carried();
    assert_eq!(carried["ready"], false, "{carried}");
    assert_eq!(
        carried["unverified"]["android"],
        "unverified (no verification record)"
    );
    let (_, text) = f.track("markdown");
    assert!(
        text.contains("no: android unverified (no verification record)"),
        "{text}"
    );
}

/// A platform the release builds but the entry has no record for is unknown, not ready.
#[test]
fn unrecorded_platform_is_unknown() {
    let f = Fixture::new("unknown");
    fs::write(
        f.0.join("tracker/releases.yaml"),
        "- id: \"1.0.0\"\n  state: candidate\n  title: First release\n  builds: { ios: \"1\", web: \"1\" }\n  carries: [reader.open-book]\n",
    )
    .expect("releases");
    let toml = fs::read_to_string(f.0.join("catalog.toml")).expect("toml");
    fs::write(
        f.0.join("catalog.toml"),
        toml.replace(
            "android = \"native\"\n",
            "android = \"native\"\nweb = \"native\"\n",
        ),
    )
    .expect("toml");
    let carried = f.carried();
    assert_eq!(carried["ready"], false, "{carried}");
    assert_eq!(carried["unverified"]["web"], "unknown (no record)");
}

/// The first real record: galley#163's claim at its merge commit, verified only for the
/// steps an outside checker ran; the Linux-only part stays unverified.
#[test]
fn galley_163_record_verifies_only_what_was_checked() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("records/galley-pr-163");
    let out = Command::new(env!("CARGO_BIN_EXE_concordance"))
        .arg("validate")
        .arg(&dir)
        .output()
        .expect("run CLI");
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let printed = format!("{}{}", String::from_utf8_lossy(&out.stdout), stderr(&out));
    assert!(
        printed.contains("dab111500a71d51c60b3b45016c7627568380d80"),
        "{printed}"
    );
    let catalog = concordance::Catalog::load(&dir).expect("catalog");
    let checked = &catalog.entries["ci.main-steps-pass-macos"].platforms["galley"];
    assert_eq!(checked.unverified_reason(), None);
    let linux = &catalog.entries["ci.main-steps-pass-linux"].platforms["galley"];
    assert_eq!(linux.unverified_reason(), Some("no verification record"));
}
