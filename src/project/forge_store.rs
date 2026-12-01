//! A project's optional evidence branch. Each immutable record has one name per subject.
use super::{problem, publication};
use crate::project_record::{self, Record, RecordSet};
use crate::Result;
use serde::Deserialize;
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn api(method: &str, path: &str, body: Option<&Value>, raw: bool) -> Result<Option<Vec<u8>>> {
    let mut cmd = Command::new("gh");
    cmd.args(["api", "--method", method, "-H", if raw {
        "Accept: application/vnd.github.raw+json"
    } else { "Accept: application/vnd.github+json" }]);
    if body.is_some() { cmd.args(["--input", "-"]); }
    cmd.arg(path).stdin(if body.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    if let Some(body) = body {
        let mut input = child.stdin.take().ok_or("missing gh stdin")?;
        input.write_all(&serde_json::to_vec(body)?)?;
    }
    let output = child.wait_with_output()?;
    if output.status.success() { return Ok(Some(output.stdout)); }
    let error = String::from_utf8_lossy(&output.stderr);
    if method == "GET" && error.contains("HTTP 404") { return Ok(None); }
    Err(format!("{method} {path}: {}", error.trim()).into())
}

pub(super) fn checked_slug(value: &str) -> Result<&str> {
    let value = value.strip_prefix("https://github.com/").unwrap_or(value);
    let parts: Vec<_> = value.split('/').collect();
    if parts.len() != 2 || parts.iter().any(|p| p.is_empty() || *p == "." || *p == ".."
        || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))) {
        return Err("expected a GitHub owner/repository".into());
    }
    Ok(value)
}

fn check_branch(branch: &str) -> Result<()> {
    if branch.is_empty() || branch.starts_with('.') || branch.contains("..") || branch.ends_with(".lock")
        || !branch.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
        return Err("expected a simple branch name, such as typeset-records".into());
    }
    Ok(())
}

fn head(repo: &str, branch: &str) -> Result<String> {
    check_branch(branch)?;
    let data = api("GET", &format!("repos/{repo}/git/ref/heads/{branch}"), None, false)?
        .ok_or("evidence branch unavailable; select an existing branch")?;
    let response: Value = serde_json::from_slice(&data)?;
    let sha = response["object"]["sha"].as_str().ok_or("missing evidence branch SHA")?;
    if response["object"]["type"] != "commit" || !crate::schema::exact_commit(sha) {
        return Err("invalid evidence branch head".into());
    }
    Ok(sha.to_owned())
}

fn record_path(revision: &str, id: &str) -> String {
    format!("revisions/{revision}/records/{id}.json")
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let bits = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for index in 0..4 {
            encoded.push(if index <= chunk.len() {
                ALPHABET[((bits >> (18 - index * 6)) & 63) as usize] as char
            } else { '=' });
        }
    }
    encoded
}

fn parse(bytes: &[u8]) -> Result<Record> {
    if bytes.len() > 1024 * 1024 { return Err("record exceeds 1 MiB".into()); }
    project_record::parse(std::str::from_utf8(bytes)?).map_err(problem)
}

fn coordinates(record: &Record) -> (&str, &str) {
    match record {
        Record::Claim(c) => (&c.repository, &c.commit),
        Record::Check(c) => (&c.repository, &c.commit),
    }
}

fn existing(repo: &str, pin: &str, revision: &str, id: &str) -> Result<Option<Record>> {
    let path = record_path(revision, id);
    api("GET", &format!("repos/{repo}/contents/{path}?ref={pin}"), None, true)?
        .map(|bytes| parse(&bytes)).transpose()
}

/// Reconcile a terminal Galley return against the selected evidence branch without publishing.
pub(super) fn confirmed_check(check: &project_record::Check, repo: &str, branch: &str) -> Result<Value> {
    let repo = checked_slug(repo)?;
    let pin = head(repo, branch)?;
    match existing(repo, &pin, &check.commit, &check.id)? {
        Some(Record::Check(old)) if &old == check => Ok(json!({"state":"already-published","repository":repo,
            "revision":check.commit,"record":check.id,"branch":branch,"storageRevision":pin,
            "path":record_path(&check.commit,&check.id)})),
        _ => Err("Galley returned this digest but the selected evidence branch lacks the identical check".into()),
    }
}

pub(super) fn publish(file: &Path, repo: &str, branch: &str) -> Result<Value> {
    publish_record(parse(&fs::read(file)?)?, repo, branch)
}

pub(super) fn publish_record(record: Record, repo: &str, branch: &str) -> Result<Value> {
    let repo = checked_slug(repo)?;
    let (subject, revision) = coordinates(&record);
    if !checked_slug(subject)?.eq_ignore_ascii_case(repo) { return Err("record targets another repo".into()); }
    let pin = head(repo, branch)?;
    let path = record_path(revision, record.id());
    let result = |state: &str, storage: &str| json!({"state":state,"repository":repo,"revision":revision,
        "record":record.id(),"branch":branch,"storageRevision":storage,"path":path});
    if let Some(old) = existing(repo, &pin, revision, record.id())? {
        if old == record { return Ok(result("already-published", &pin)); }
        return Err(format!("immutable record conflict at {path}").into());
    }
    let subject_bytes = api("GET", &format!("repos/{repo}/git/commits/{revision}"), None, false)?
        .ok_or("subject commit is unavailable from the repository")?;
    let selected: Value = serde_json::from_slice(&subject_bytes)?;
    if selected["sha"].as_str() != Some(revision) { return Err("subject commit differs".into()); }
    if let Record::Check(check) = &record {
        let Some(Record::Claim(claim)) = existing(repo, &pin, revision, &check.claim)? else {
            return Err("publish the claim on this evidence branch first".into());
        };
        project_record::assess(&claim, check).map_err(problem)?;
    }
    let bytes = match &record {
        Record::Claim(c) => serde_json::to_vec_pretty(c)?,
        Record::Check(c) => serde_json::to_vec_pretty(c)?,
    };
    let payload = json!({"message":format!("Record {} for {revision}", record.id()),
        "branch":branch,"content":base64(&bytes)});
    let target = format!("repos/{repo}/contents/{path}");
    // Omit the blob SHA deliberately. GitHub only creates the path if it is absent.
    match api("PUT", &target, Some(&payload), false) {
        Ok(Some(bytes)) => {
            let response: Value = serde_json::from_slice(&bytes)?;
            let commit = response["commit"]["sha"].as_str().filter(|s| crate::schema::exact_commit(s))
                .ok_or("GitHub returned no publication revision")?;
            Ok(result("published", commit))
        }
        Ok(None) => Err("no publication receipt".into()),
        Err(error) => {
            let latest = head(repo, branch)?;
            if existing(repo, &latest, revision, record.id())?.as_ref() == Some(&record) {
                Ok(result("already-published", &latest))
            } else { Err(error) }
        }
    }
}

pub(super) fn collect(set: &mut RecordSet, repo: &str, revision: &str, branch: &str) -> Result<String> {
    let repo = checked_slug(repo)?;
    if !crate::schema::exact_commit(revision) { return Err("expected full subject SHA".into()); }
    let pin = head(repo, branch)?;
    let collection = format!("revisions/{revision}/records");
    let Some(data) = api("GET", &format!("repos/{repo}/contents/{collection}?ref={pin}"), None, false)? else {
        return Ok(pin);
    };
    #[derive(Deserialize)]
    struct File { name: String, path: String, size: usize, #[serde(rename="type")] kind: String }
    let files: Vec<File> = serde_json::from_slice(&data)?;
    if files.len() > 128 { return Err("more than 128 records; use the local records directory".into()); }
    for file in files {
        let id = file.name.strip_suffix(".json").ok_or("unexpected entry in record listing")?;
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-".contains(&b))
            || file.path != record_path(revision,id) || file.kind != "file" || file.size > 1024*1024 {
            return Err("invalid file in evidence branch".into());
        }
        let record = existing(repo, &pin, revision, id)?.ok_or("listed record is missing")?;
        let (subject, commit) = coordinates(&record);
        if record.id() != id || !checked_slug(subject)?.eq_ignore_ascii_case(repo) || commit != revision {
            return Err("record does not match its published coordinates".into());
        }
        publication::insert(set, record)?;
    }
    Ok(pin)
}

/// Read one immutable claim at a pinned evidence-branch head, with no unrelated record reads.
pub(super) fn claim_at(
    repo: &str, revision: &str, branch: &str, id: &str,
) -> Result<(String, Option<project_record::Claim>)> {
    let repo = checked_slug(repo)?;
    if !crate::schema::exact_commit(revision) || !crate::schema::valid_record_id(id) {
        return Err("invalid published claim coordinates".into());
    }
    let pin = head(repo, branch)?;
    let claim = match existing(repo, &pin, revision, id)? {
        None => None,
        Some(Record::Claim(claim)) if claim.id == id && claim.commit == revision &&
            checked_slug(&claim.repository)?.eq_ignore_ascii_case(repo) => Some(claim),
        Some(_) => return Err("published claim differs from its record ID, repository, revision or kind".into()),
    };
    Ok((pin, claim))
}
