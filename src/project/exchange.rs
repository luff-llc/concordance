//! Participant-scoped Galley exchange with a pinned GitHub publication.
mod digest;
pub(super) use digest::sha256;

use super::{bundle, forge_store, load, problem};
use crate::project_github_source::{self as github, Revision};
use crate::project_record::{self, Check, Record};
use crate::Result;
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) struct Galley<'a> { pub project: &'a str, pub agent: Option<&'a str> }

/// Galley's existing CLI reads a regular file. Never put exchange payloads in argv.
struct Input(PathBuf);
impl Input {
    fn new(data: &Value) -> Result<Self> {
        static NONCE: AtomicU64 = AtomicU64::new(0);
        for _ in 0..128 {
            let path = std::env::temp_dir().join(format!("concordance-exchange-{}-{}", std::process::id(), NONCE.fetch_add(1, Ordering::Relaxed)));
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)] { use std::os::unix::fs::OpenOptionsExt; options.mode(0o600); }
            let mut out = match options.open(&path) {
                Ok(file) => file,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            };
            let guard = Self(path);
            serde_json::to_writer(&mut out, data)?;
            out.flush()?;
            return Ok(guard);
        }
        Err("could not allocate a private Galley input".into())
    }
}
impl Drop for Input { fn drop(&mut self) { let _ = fs::remove_file(&self.0); } }

impl Galley<'_> {
    pub(super) fn call(&self, operation: &str, data: &Value) -> Result<Value> {
        if !matches!(operation, "show" | "inbox" | "export" | "ack" | "respond")
            || !data.is_object() || self.project.trim().is_empty() || self.project.starts_with('-')
            || self.agent.is_some_and(|s| s.trim().is_empty() || s.starts_with('-')) {
            return Err("invalid Galley participant binding or operation".into());
        }
        let input = Input::new(data)?;
        let mut cmd = Command::new("galley");
        cmd.args(["exchange", operation, "--project", self.project, "--input"]).arg(&input.0);
        if let Some(agent) = self.agent { cmd.args(["--agent", agent]); }
        let output = cmd.stdin(Stdio::null()).output()?;
        if !output.status.success() {
            return Err(format!("Galley {operation}: {}", String::from_utf8_lossy(&output.stderr).trim()).into());
        }
        Ok(serde_json::from_slice(&output.stdout)?)
    }

    pub(super) fn request(&self, message: &str) -> Result<Value> {
        if message.trim().is_empty() { return Err("provide the addressed message ID".into()); }
        let envelope = self.call("show", &json!({"messageId":message}))?;
        let row = &envelope["request"];
        if row["id"] != message || row["to"].as_str().is_none_or(str::is_empty)
            || row["version"].as_u64().is_none() || row["units"].as_array().is_none_or(|v| v.is_empty()) {
            return Err("Galley returned a malformed or unrelated request".into());
        }
        Ok(row.clone())
    }

    pub(super) fn addressed(&self, request: &Value) -> Result<()> {
        let inbox = self.call("inbox", &json!({"pages":1}))?;
        let actor = inbox["actor"].as_str().filter(|a| !a.is_empty()).ok_or("Galley returned no inbox actor")?;
        if request["to"] != actor { return Err("the saved participant is not the addressed recipient".into()); }
        Ok(())
    }
}

/// Sorted UTF-8 JSON with only portable integers (check records contain no float fields).
pub(super) fn fingerprint(value: &Value) -> Result<String> {
    fn portable(v: &Value) -> bool {
        match v {
            Value::Number(n) => n.as_i64().is_some_and(|v| v.unsigned_abs() <= 9_007_199_254_740_991),
            Value::Array(xs) => xs.iter().all(portable),
            Value::Object(fields) => fields.values().all(portable),
            _ => true,
        }
    }
    if !portable(value) { return Err("canonical evidence requires safe JSON integers".into()); }
    // serde_json::Map uses BTreeMap without preserve_order. Keep this stable if its features change.
    let mut sorted = value.clone();
    sorted.sort_all_objects();
    Ok(sha256(&serde_json::to_vec(&sorted)?))
}

fn subject_matches(request: &Value, check: &Check, slug: &str) -> Result<()> {
    let repo = request["repository"].as_str().ok_or("request has no repository")?;
    if !forge_store::checked_slug(repo)?.eq_ignore_ascii_case(slug) || request["revision"] != check.commit
        || request["claim"] != check.claim {
        return Err("request does not match the selected repository, claim and revision".into());
    }
    let units = request["units"].as_array().ok_or("missing request units")?;
    for id in units {
        if !check.units.iter().any(|u| id.as_str() == Some(u.unit.as_str())) {
            return Err("the check must cover every requested unit, including units that did not run".into());
        }
    }
    Ok(())
}

fn returned(request: &Value, check: &Check, contribution: &str) -> Result<bool> {
    let response = &request["response"];
    if response.is_null() { return Ok(false); }
    if response["kind"] == "returned" && response["checkId"] == check.id && response["contribution"] == contribution {
        return Ok(true);
    }
    Err("the request already has a different terminal response".into())
}

fn open_delivery(request: &Value) -> Result<()> {
    if !matches!(request["delivery"].as_str(), Some("queued" | "delivered" | "acknowledged")) {
        return Err("the request is held or unavailable".into());
    }
    Ok(())
}

pub(super) fn return_check(path: &Path, repository: &str, branch: &str, message: &str, galley: &Galley<'_>) -> Result<Value> {
    let Record::Check(check) = project_record::load(path).map_err(problem)? else { return Err("return requires a check".into()); };
    return_record(&check, repository, branch, message, galley)
}

pub(super) fn return_record(check: &Check, repository: &str, branch: &str, message: &str, galley: &Galley<'_>) -> Result<Value> {
    let slug = forge_store::checked_slug(repository)?;
    if !slug.eq_ignore_ascii_case(forge_store::checked_slug(&check.repository)?) {
        return Err("publication destination differs from check repository".into());
    }
    let contribution = format!("urn:typeset:sha256:{}", fingerprint(&serde_json::to_value(check)?)?);
    let inspect = || -> Result<Value> {
        let row = galley.request(message)?;
        subject_matches(&row, check, slug)?;
        Ok(row)
    };
    let first = inspect()?;
    galley.addressed(&first)?;
    if returned(&first, check, &contribution)? {
        let publication = forge_store::confirmed_check(check, slug, branch)?;
        return Ok(json!({"state":"already-returned","request":message,"contribution":contribution,
            "publication":publication,"galleyVersion":first["version"]}));
    }
    open_delivery(&first)?;
    let publication = forge_store::publish_record(Record::Check(check.clone()), slug, branch)?;
    let latest = inspect()?;
    if latest["to"] != first["to"] { return Err("the addressed recipient changed after publication".into()); }
    if !returned(&latest, check, &contribution)? {
        open_delivery(&latest)?;
        let version = &latest["version"];
        let id = fingerprint(&json!([message, contribution, version]))?;
        let storage = publication["storageRevision"].as_str().ok_or("missing GitHub storage revision")?;
        let path = publication["path"].as_str().ok_or("missing GitHub publication path")?;
        let args = json!({"requestId":format!("return-{id}"), "messageId":message, "expectedVersion":version,
            "revision":check.commit, "kind":"returned", "note":format!("https://github.com/{slug}/blob/{storage}/{path}"),
            "checkId":check.id,"contribution":contribution});
        // A competing CAS or lost response may have completed this exact operation.
        if let Err(error) = galley.call("respond", &args) {
            let confirmed = inspect().and_then(|r| returned(&r, check, &contribution)).unwrap_or(false);
            if !confirmed { return Err(format!("record published at {storage}; Galley return unconfirmed: {error}").into()); }
        }
    }
    let last = inspect()?;
    if !returned(&last, check, &contribution)? { return Err("published check has no confirmed Galley return".into()); }
    Ok(json!({"state":"returned","request":message,"contribution":contribution,"publication":publication,"galleyVersion":last["version"]}))
}

fn time() -> Result<(u64, String)> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?;
    let stamp = crate::log::timestamp_from_unix(now.as_secs().try_into()?);
    let text = format!("{}.{:03}Z", stamp.trim_end_matches('Z'), now.subsec_millis());
    Ok((now.as_millis().try_into()?, text))
}

pub(super) fn collect_github(repository: &str, number: u32, expect: &str, record_branch: Option<&str>,
    records: Option<&Path>, galley: &Galley<'_>) -> Result<Value> {
    collect(repository, number, Revision::Head, Some(expect), record_branch, records, None, Some(galley))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn collect(repository: &str, number: u32, revision: Revision, expect: Option<&str>,
    record_branch: Option<&str>, records: Option<&Path>, exchange: Option<&Path>, galley: Option<&Galley<'_>>) -> Result<Value> {
    if galley.is_some() && (exchange.is_some() || expect.is_none_or(|v| !crate::schema::exact_commit(v))) {
        return Err("fresh Galley collection requires --expect and cannot use a cached --exchange".into());
    }
    let (started_ms, started) = time()?;
    let slug = forge_store::checked_slug(repository)?;
    let snapshot = github::fetch(slug, number, revision)?;
    if expect.is_some_and(|e| !e.eq_ignore_ascii_case(&snapshot.selected_sha)) { return Err("PR selected a different revision".into()); }
    let mut set = records.map(load).transpose()?.unwrap_or_default();
    let publication = record_branch.map(|branch| forge_store::collect(&mut set, slug, &snapshot.selected_sha, branch)
        .map(|revision| json!({"branch":branch,"revision":revision}))).transpose()?;
    let source = json!({"repository":format!("https://github.com/{}",slug.to_ascii_lowercase()),
        "revision":snapshot.selected_sha,"url":snapshot.html_url});
    let mut bundle = bundle::from_snapshot(snapshot, set)?;
    bundle.record_store = publication;
    if let Some(binding) = galley { bundle.exchange_value(binding.call("export", &json!({"source":source}))?)?; }
    else { bundle.exchange(exchange)?; }
    let mut document = serde_json::to_value(bundle)?;
    if galley.is_some() {
        let (finished_ms, finished) = time()?;
        if finished_ms < started_ms { return Err("clock moved backwards during collection".into()); }
        document["collection"] = json!({"method":"typeset-participant-snapshot/v1","startedAt":started,
            "finishedAt":finished,"startedAtMs":started_ms,"finishedAtMs":finished_ms});
    }
    Ok(document)
}
