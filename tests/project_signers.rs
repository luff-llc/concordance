use concordance::project_signers::{verify, Action, CandidateSource, Scope, TrustSource};
use concordance::Result;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/project-signers")
}

fn verify_fixture(
    fixture: &str,
    trust: TrustSource<'_>,
    commit: Option<&str>,
) -> Result<concordance::project_signers::VerifiedSigner> {
    let root = fixture_root().join(fixture);
    let bytes = fs::read(root.join("record.toml"))?;
    let scope = toml::from_str(std::str::from_utf8(&bytes)?)?;
    verify(
        trust,
        CandidateSource {
            root: &root,
            commit,
        },
        &bytes,
        &root.join("record.toml.sig"),
        &scope,
    )
}

#[test]
fn accepts_verified_key_and_reports_delegated_authority() {
    let verified = verify_fixture(
        "authorized",
        TrustSource::Local {
            path: &fixture_root().join("trusted/active.toml"),
            revision: "test-active-v1",
        },
        None,
    )
    .expect("authorized");
    assert_eq!(verified.principal, "sample-signer");
    assert!(verified.fingerprint.starts_with("SHA256:"));
    assert_eq!(verified.delegated_by, "sample-delegator");
    assert_eq!(verified.scope.project, "sample-project");
    assert_eq!(verified.scope.repo, "sample/pilot");
    assert_eq!(verified.scope.action, Action::Claim);
    assert_eq!(verified.trust_revision, "test-active-v1");
}

#[test]
fn rejects_unknown_revoked_aliased_and_out_of_scope_keys() {
    let root = fixture_root().join("trusted");
    for (fixture, policy, reason) in [
        ("unknown", "active.toml", "unknown signer key"),
        ("revoked", "revoked.toml", "revoked signer key"),
        ("aliased", "aliased.toml", "aliased signer key"),
        ("out-of-scope", "active.toml", "out-of-scope signer key"),
    ] {
        let error = verify_fixture(
            fixture,
            TrustSource::Local {
                path: &root.join(policy),
                revision: fixture,
            },
            None,
        )
        .expect_err(fixture);
        assert!(error.to_string().starts_with(reason), "{fixture}: {error}");
    }
}

#[test]
fn requires_exact_bytes_and_exact_project_and_repository() {
    let root = fixture_root();
    let candidate = root.join("authorized");
    let signature = candidate.join("record.toml.sig");
    let policy = root.join("trusted/active.toml");
    let mut bytes = fs::read(candidate.join("record.toml")).expect("record");
    let scope: Scope = toml::from_str(std::str::from_utf8(&bytes).expect("UTF-8")).expect("scope");
    let check = |bytes: &[u8], scope: &Scope| {
        verify(
            TrustSource::Local {
                path: &policy,
                revision: "test-active-v1",
            },
            CandidateSource {
                root: &candidate,
                commit: None,
            },
            bytes,
            &signature,
            scope,
        )
        .expect_err("invalid or unauthorized")
        .to_string()
    };
    let wrong_project = Scope {
        project: "other-project".into(),
        ..scope.clone()
    };
    let wrong_repo = Scope {
        repo: "sample/other".into(),
        ..scope.clone()
    };
    assert!(check(&bytes, &wrong_project).starts_with("out-of-scope signer key"));
    assert!(check(&bytes, &wrong_repo).starts_with("out-of-scope signer key"));

    bytes.push(b'\n');
    assert_eq!(check(&bytes, &scope), "invalid record signature");
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "concordance-signers-{name}-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir(&path).expect("create test directory");
        Self(path)
    }

    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.0)
            .args(["-c", "user.name=Fixture", "-c", "user.email=fixture"])
            .args(args)
            .output()
            .expect("git");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)
            .expect("git output")
            .trim()
            .to_owned()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn uses_pinned_policy_not_candidate_policy_or_mutable_ref() {
    let repo = TempDir::new("git");
    let root = fixture_root();
    let policy = repo.0.join("policy.toml");
    repo.git(&["init", "--quiet"]);
    fs::copy(root.join("trusted/active.toml"), &policy).expect("trusted policy");
    repo.git(&["add", "policy.toml"]);
    repo.git(&["commit", "--no-gpg-sign", "-m", "Trusted policy"]);
    let trusted = repo.git(&["rev-parse", "HEAD"]);
    fs::copy(root.join("trusted/revoked.toml"), &policy).expect("candidate policy");
    repo.git(&["add", "policy.toml"]);
    repo.git(&["commit", "--no-gpg-sign", "-m", "Candidate policy"]);
    let candidate = repo.git(&["rev-parse", "HEAD"]);
    let source = |commit| TrustSource::Git {
        repo: &repo.0,
        commit,
        path: Path::new("policy.toml"),
    };
    let verified = verify_fixture("authorized", source(&trusted), Some(&candidate))
        .expect("read trusted policy, not worktree");
    assert_eq!(verified.trust_revision, trusted);
    for (commit, error) in [
        (
            candidate.as_str(),
            "trusted policy commit is the candidate commit",
        ),
        ("HEAD", "trusted policy commit must be a full object ID"),
    ] {
        assert_eq!(
            verify_fixture("authorized", source(commit), Some(&candidate))
                .expect_err("invalid trust pin")
                .to_string(),
            error
        );
    }
}

#[test]
fn rejects_candidate_local_policy_and_malformed_trusted_policy() {
    let checkout = TempDir::new("checkout");
    let policy = checkout.0.join("policy.toml");
    let root = fixture_root();
    fs::copy(root.join("trusted/active.toml"), &policy).expect("copy candidate policy");
    let candidate = root.join("authorized");
    let bytes = fs::read(candidate.join("record.toml")).expect("record");
    let scope = toml::from_str(std::str::from_utf8(&bytes).expect("UTF-8")).expect("scope");
    let error = verify(
        TrustSource::Local {
            path: &policy,
            revision: "do-not-trust",
        },
        CandidateSource {
            root: &checkout.0,
            commit: None,
        },
        &bytes,
        &candidate.join("record.toml.sig"),
        &scope,
    )
    .expect_err("candidate local policy");
    assert_eq!(
        error.to_string(),
        "trusted policy path is inside the candidate tree"
    );

    fs::write(&policy, "signers = [\"not a grant\"]").expect("malformed policy");
    let error = verify_fixture(
        "authorized",
        TrustSource::Local {
            path: &policy,
            revision: "test-malformed",
        },
        None,
    )
    .expect_err("malformed trusted policy");
    assert!(error.to_string().starts_with("malformed signer policy"));
}

#[test]
fn rejects_invisible_and_non_ascii_policy_identifiers() {
    let checkout = TempDir::new("invalid-identifiers");
    let policy = checkout.0.join("policy.toml");
    let active = fs::read_to_string(fixture_root().join("trusted/active.toml")).expect("policy");
    for (original, invalid) in [
        ("sample-delegator", "\u{200b}"),
        ("sample/pilot", "sample/\u{202e}pilot"),
        ("sample-signer", "s\u{0430}mple-signer"),
    ] {
        let modified = active.replacen(original, invalid, 1);
        assert_ne!(modified, active);
        fs::write(&policy, modified).expect("write policy");
        let error = verify_fixture(
            "authorized",
            TrustSource::Local {
                path: &policy,
                revision: "test-invalid-identifiers",
            },
            None,
        )
        .expect_err(original);
        assert_eq!(
            error.to_string(),
            "malformed signer policy: missing or invalid grant field",
            "{original}"
        );
    }
}
