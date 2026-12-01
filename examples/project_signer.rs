use concordance::project_signers::{verify, CandidateSource, Scope, TrustSource};
use concordance::Result;
use std::fs;
use std::path::{Path, PathBuf};

fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let candidate = args
        .next()
        .filter(|_| args.next().is_none())
        .ok_or("usage: project_signer <fixture-directory>")?;
    let candidate = PathBuf::from(candidate).canonicalize()?;
    let trusted_root = Path::new("examples/project-signers").canonicalize()?;
    let (policy, revision) = match candidate
        .strip_prefix(&trusted_root)
        .ok()
        .and_then(Path::to_str)
    {
        Some("authorized" | "unknown" | "out-of-scope") => ("active.toml", "test-active-v1"),
        Some("revoked") => ("revoked.toml", "test-revoked-v1"),
        Some("aliased") => ("aliased.toml", "test-aliased-v1"),
        _ => return Err("expected a bundled project signer fixture".into()),
    };

    let record = fs::read(candidate.join("record.toml"))?;
    let scope: Scope = toml::from_str(std::str::from_utf8(&record)?)?;
    let verified = verify(
        TrustSource::Local {
            path: &trusted_root.join("trusted").join(policy),
            revision,
        },
        CandidateSource {
            root: &candidate,
            commit: None,
        },
        &record,
        &candidate.join("record.toml.sig"),
        &scope,
    )?;
    println!(
        "authorized: {} ({}) delegated by {}; project={}, repo={}, action={:?}, trust_revision={}",
        verified.principal,
        verified.fingerprint,
        verified.delegated_by,
        verified.scope.project,
        verified.scope.repo,
        verified.scope.action,
        verified.trust_revision
    );
    Ok(())
}

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("rejected: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
