use super::{load, problem};
use crate::project_record::{self, Record, RecordSet};
use crate::project_signers::{self, Action, CandidateSource, Scope, TrustSource};
use crate::Result;
use serde_json::{json, Value};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(super) fn insert(set: &mut RecordSet, record: Record) -> Result<()> {
    let id = record.id();
    let existing = set.claims.get(id).map(|v| Record::Claim(v.clone()))
        .or_else(|| set.checks.get(id).map(|v| Record::Check(v.clone())));
    if let Some(old) = existing {
        return if old == record { Ok(()) } else { Err(format!("conflicting immutable record: {id}").into()) };
    }
    match record {
        Record::Claim(row) => { set.claims.insert(row.id.clone(), row); }
        Record::Check(row) => { set.checks.insert(row.id.clone(), row); }
    }
    Ok(())
}

/// Writers share a file lock. Readers see either the complete file or no file.
pub(super) fn put(root: &Path, bytes: &[u8]) -> Result<PathBuf> {
    let record = project_record::parse(std::str::from_utf8(bytes)?).map_err(problem)?;
    fs::create_dir_all(root)?;
    let root = root.canonicalize()?;
    let lock = OpenOptions::new().create(true).truncate(false).read(true).write(true)
        .open(root.join(".typeset-write.lock"))?;
    lock.lock()?;
    let directory = root.join(format!("{}s", record.kind()));
    fs::create_dir_all(&directory)?;
    if directory.canonicalize()? != directory {
        return Err("record store directory must be directly inside the project".into());
    }
    let path = directory.join(format!("{}.yaml", record.id()));
    let mut set = load(&root)?;
    insert(&mut set, record)?;
    let problems = set.link_problems();
    if !problems.is_empty() { return Err(problem(problems)); }
    match fs::symlink_metadata(&path) {
        Ok(entry) if entry.is_file() && fs::read(&path)? == bytes => return Ok(path),
        Ok(_) => return Err(format!("immutable path already exists: {}", path.display()).into()),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let (temp, mut file) = loop {
        let suffix = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let p = directory.join(format!(".pending-{}-{suffix}", std::process::id()));
        match File::create_new(&p) {
            Ok(file) => break (p, file),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    };
    let published = (|| -> Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::hard_link(&temp, &path)?;
        File::open(&directory)?.sync_all()?;
        Ok(())
    })();
    fs::remove_file(&temp)?;
    published?;
    Ok(path)
}

pub(super) fn signer(root: &Path, path: &Path, signature: &Path, policy: &Path, revision: &str) -> Result<Value> {
    let root = root.canonicalize()?;
    let path = path.canonicalize()?;
    if !path.starts_with(&root) { return Err("record must be inside the candidate project".into()); }
    let bytes = fs::read(path)?;
    let record = project_record::parse(std::str::from_utf8(&bytes)?).map_err(problem)?;
    let (repo, commit, attribution, action) = match &record {
        Record::Claim(c) => (&c.repository, &c.commit, &c.attribution, Action::Claim),
        Record::Check(c) => (&c.repository, &c.commit, &c.attribution, Action::Check),
    };
    // Repository-scoped projects use the repository identifier in the signed bytes
    // as both policy coordinates. A record cannot select an unrelated project.
    let scope = Scope { project: repo.clone(), repo: repo.clone(), action };
    let signer = project_signers::verify(
        TrustSource::Local { path: policy, revision },
        CandidateSource { root: &root, commit: Some(commit) }, &bytes, signature, &scope)?;
    Ok(json!({"record":record.id(), "action":record.kind(), "repository":repo,
        "revision":commit, "signer":signer.principal, "fingerprint":signer.fingerprint,
        "delegatedBy":signer.delegated_by, "policyRevision":signer.trust_revision,
        "declaredAuthor":attribution.author.id, "declaredPrincipal":attribution.principal}))
}

/// Each party signs precisely the original record bytes. ssh-keygen keeps custody of the key.
pub(super) fn sign(path: &Path, key: &Path) -> Result<()> {
    use std::process::{Command,Stdio};
    let bytes = fs::read(path)?;
    project_record::parse(std::str::from_utf8(&bytes)?).map_err(problem)?;
    let mut child = Command::new("ssh-keygen").args(["-Y","sign","-f"]).arg(key)
        .args(["-n",project_signers::SIGNATURE_NAMESPACE,"-"]).stdin(Stdio::piped())
        .stdout(Stdio::inherit()).stderr(Stdio::inherit()).spawn()?;
    child.stdin.take().ok_or("missing signing input")?.write_all(&bytes)?;
    if !child.wait()?.success() { return Err("ssh-keygen refused to sign the record".into()); }
    Ok(())
}

pub(super) fn attested_pair(
    root: &Path, claim_path: &Path, check_path: &Path, claim_signature: &Path,
    check_signature: &Path, policy: &Path, revision: &str,
) -> Result<Value> {
    let root = root.canonicalize()?;
    // Capture each record once for both the signature and the semantic assessment.
    let read = |path: &Path| -> Result<(Vec<u8>,Record)> {
        let path = path.canonicalize()?;
        if !path.starts_with(&root) { return Err("record outside the candidate project".into()); }
        let bytes = fs::read(path)?;
        let record = project_record::parse(std::str::from_utf8(&bytes)?).map_err(problem)?;
        Ok((bytes, record))
    };
    let (claim_bytes, Record::Claim(claim)) = read(claim_path)? else { return Err("expected claim".into()) };
    let (check_bytes, Record::Check(check)) = read(check_path)? else { return Err("expected check".into()) };
    let assessment = project_record::assess(&claim, &check).map_err(problem)?;
    let verify = |bytes: &[u8], signature: &Path, action| {
        let scope = Scope {project:claim.repository.clone(), repo:claim.repository.clone(), action};
        project_signers::verify(TrustSource::Local {path:policy, revision},
            CandidateSource {root:&root, commit:Some(&claim.commit)}, bytes, signature, &scope)
    };
    let builder = verify(&claim_bytes, claim_signature, Action::Claim)?;
    let reviewer = verify(&check_bytes, check_signature, Action::Check)?;
    let distinct = builder.principal != reviewer.principal && builder.fingerprint != reviewer.fingerprint;
    Ok(json!({"claim":claim.id, "check":check.id, "repository":claim.repository, "revision":claim.commit,
        "assessment":assessment, "policyRevision":revision, "claimSigner":builder.principal,
        "claimKey":builder.fingerprint, "checkSigner":reviewer.principal, "checkKey":reviewer.fingerprint,
        "distinctAuthorizedSigners":distinct, "independentlyAttested":distinct && assessment.verifies}))
}
