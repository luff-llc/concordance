//! Verify OpenSSH signatures against an independently selected project signer policy.
//!
//! The caller selects the policy path or commit out of band, never from the record or
//! its branch. The policy attests to delegated authority; a signature attests to key
//! possession, not to the named delegator's own signature or to the record's truth.

use crate::Result;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Component, Path};
use std::process::{Command, Output, Stdio};

pub const SIGNATURE_NAMESPACE: &str = "concordance/project-record";

/// A policy file or commit pinned by the verifier independently of the candidate.
pub enum TrustSource<'a> {
    Local {
        path: &'a Path,
        /// Verifier-supplied identifier for this trusted copy of the policy.
        revision: &'a str,
    },
    Git {
        repo: &'a Path,
        commit: &'a str,
        path: &'a Path,
    },
}

/// The candidate's checkout or input tree, and its full commit ID if sourced from Git.
pub struct CandidateSource<'a> {
    pub root: &'a Path,
    pub commit: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Claim,
    Check,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub project: String,
    pub repo: String,
    pub action: Action,
}

#[derive(Debug, PartialEq, Eq)]
pub struct VerifiedSigner {
    pub principal: String,
    pub fingerprint: String,
    pub delegated_by: String,
    pub scope: Scope,
    pub trust_revision: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    signers: Vec<Grant>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    principal: String,
    public_key: String,
    delegated_by: String,
    project: String,
    repo: String,
    actions: Vec<Action>,
    #[serde(default)]
    revoked: bool,
}

/// Verify a detached signature over the exact record bytes and authorize its signer
/// for `scope`. Callers must obtain that scope from those same bytes and check it
/// against the operation they are admitting; this verifier does not parse records.
pub fn verify(
    trust: TrustSource<'_>,
    candidate: CandidateSource<'_>,
    record: &[u8],
    signature: &Path,
    scope: &Scope,
) -> Result<VerifiedSigner> {
    let (policy, trust_revision) = load_policy(trust, candidate)?;
    let mut grants: BTreeMap<String, Vec<Grant>> = BTreeMap::new();
    for grant in policy.signers {
        if !identifier(&grant.principal)
            || !identifier(&grant.delegated_by)
            || !identifier(&grant.project)
            || !identifier(&grant.repo)
            || grant.actions.is_empty()
        {
            return crate::fail("malformed signer policy: missing or invalid grant field");
        }
        let fingerprint = key_fingerprint(&grant.public_key)?;
        let entries = grants.entry(fingerprint.clone()).or_default();
        if entries
            .first()
            .is_some_and(|entry| entry.principal != grant.principal)
        {
            return crate::fail(format!("aliased signer key: {fingerprint}"));
        }
        entries.push(grant);
    }

    let output = ssh_keygen(
        Command::new("ssh-keygen")
            .args(["-Y", "check-novalidate", "-n", SIGNATURE_NAMESPACE, "-s"])
            .arg(signature),
        record,
    )?;
    if !output.status.success() {
        return crate::fail("invalid record signature");
    }
    let fingerprint = std::str::from_utf8(&output.stdout)?
        .trim_end()
        .strip_prefix(&format!("Good \"{SIGNATURE_NAMESPACE}\" signature with "))
        .and_then(|line| line.split_once(" key "))
        .map(|(_, fingerprint)| fingerprint)
        .filter(|fingerprint| sha256_fingerprint(fingerprint))
        .ok_or("cannot read verified signer fingerprint from ssh-keygen")?;
    let entries = grants
        .get(fingerprint)
        .ok_or_else(|| format!("unknown signer key: {fingerprint}"))?;
    if entries.iter().any(|entry| entry.revoked) {
        return crate::fail(format!("revoked signer key: {fingerprint}"));
    }
    let mut matching = entries.iter().filter(|entry| {
        entry.project == scope.project
            && entry.repo == scope.repo
            && entry.actions.contains(&scope.action)
    });
    let grant = matching
        .next()
        .ok_or_else(|| format!("out-of-scope signer key: {fingerprint}"))?;
    if matching.any(|entry| entry.delegated_by != grant.delegated_by) {
        return crate::fail(format!("ambiguous delegator for signer key: {fingerprint}"));
    }
    Ok(VerifiedSigner {
        principal: grant.principal.clone(),
        fingerprint: fingerprint.to_owned(),
        delegated_by: grant.delegated_by.clone(),
        scope: scope.clone(),
        trust_revision,
    })
}

fn load_policy(trust: TrustSource<'_>, candidate: CandidateSource<'_>) -> Result<(Policy, String)> {
    if candidate
        .commit
        .is_some_and(|commit| !crate::scan_git::is_full_hash(commit))
    {
        return crate::fail("candidate commit must be a full object ID");
    }
    let (bytes, revision) = match trust {
        TrustSource::Local { path, revision } => {
            if !identifier(revision) {
                return crate::fail("local trust revision must be explicit");
            }
            let checkout = candidate.root.canonicalize()?;
            let resolved = path.canonicalize()?;
            let absolute = std::path::absolute(path)?;
            if resolved.starts_with(&checkout)
                || absolute.starts_with(&checkout)
                || absolute.starts_with(std::path::absolute(candidate.root)?)
            {
                return crate::fail("trusted policy path is inside the candidate tree");
            }
            (fs::read(resolved)?, revision.to_owned())
        }
        TrustSource::Git { repo, commit, path } => {
            if !crate::scan_git::is_full_hash(commit) {
                return crate::fail("trusted policy commit must be a full object ID");
            }
            let commit = commit.to_ascii_lowercase();
            if candidate
                .commit
                .is_some_and(|id| id.eq_ignore_ascii_case(&commit))
            {
                return crate::fail("trusted policy commit is the candidate commit");
            }
            let path = path
                .to_str()
                .filter(|path| !path.is_empty())
                .ok_or("trusted policy needs a repository-relative path")?;
            if !Path::new(path)
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
            {
                return crate::fail("trusted policy needs a repository-relative path");
            }
            let resolved = Command::new("git")
                .arg("--no-replace-objects")
                .arg("-C")
                .arg(repo)
                .args([
                    "rev-parse",
                    "--verify",
                    "--end-of-options",
                    &format!("{commit}^{{commit}}"),
                ])
                .output()?;
            if !resolved.status.success() || std::str::from_utf8(&resolved.stdout)?.trim() != commit
            {
                return crate::fail("trusted policy pin does not name a commit");
            }
            let output = Command::new("git")
                .arg("--no-replace-objects")
                .arg("-C")
                .arg(repo)
                .args(["cat-file", "blob", &format!("{commit}:{path}")])
                .output()?;
            if !output.status.success() {
                return crate::fail("cannot read trusted policy at pinned commit");
            }
            (output.stdout, commit)
        }
    };
    let policy = toml::from_str(std::str::from_utf8(&bytes)?)
        .map_err(|error| format!("malformed signer policy: {error}"))?;
    Ok((policy, revision))
}

fn identifier(value: &str) -> bool {
    !value.is_empty() && value.trim() == value && !value.chars().any(char::is_control)
}

fn sha256_fingerprint(value: &str) -> bool {
    value.strip_prefix("SHA256:").is_some_and(|digest| {
        digest.len() == 43
            && digest
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/'))
    })
}

fn key_fingerprint(key: &str) -> Result<String> {
    let mut parts = key.split_ascii_whitespace();
    let Some(kind) = parts.next() else {
        return crate::fail("malformed signer policy: missing public key");
    };
    let Some(blob) = parts.next() else {
        return crate::fail("malformed signer policy: missing public key blob");
    };
    if key.contains(['\n', '\r'])
        || !["ssh-", "ecdsa-", "sk-"]
            .iter()
            .any(|prefix| kind.starts_with(prefix))
        || kind.contains("-cert-")
    {
        return crate::fail("malformed signer policy: expected one plain OpenSSH public key");
    }
    let output = ssh_keygen(
        Command::new("ssh-keygen").args(["-l", "-E", "sha256", "-f", "-"]),
        format!("{kind} {blob}\n").as_bytes(),
    )?;
    let fingerprint = std::str::from_utf8(&output.stdout)?
        .split_ascii_whitespace()
        .nth(1)
        .filter(|fingerprint| sha256_fingerprint(fingerprint));
    match fingerprint {
        Some(fingerprint) if output.status.success() => Ok(fingerprint.to_owned()),
        _ => crate::fail("malformed signer policy: invalid OpenSSH public key"),
    }
}

fn ssh_keygen(command: &mut Command, input: &[u8]) -> Result<Output> {
    let mut child = command
        .env("LC_ALL", "C")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot run ssh-keygen: {error}"))?;
    let written = child
        .stdin
        .take()
        .ok_or("missing ssh-keygen stdin")?
        .write_all(input);
    let output = child.wait_with_output()?;
    if output.status.success() {
        written?;
    }
    Ok(output)
}
