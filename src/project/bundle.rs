use super::{problem, publication};
use crate::project_github_source::{Account, Snapshot};
use crate::project_record::{self, Assessment, Check, Claim, Record, RecordSet};
use crate::{schema::exact_commit, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const FORMAT: &str = "typeset-project/v1";

#[derive(Serialize, Deserialize)]
pub(super) struct Source {
    pub repository: String,
    pub revision: String,
    pub url: String,
}

fn repository(value: &str) -> Result<String> {
    let value = value.trim_end_matches('/');
    let gh = value.strip_prefix("https://github.com/")
        .or_else(|| (!value.contains("://")).then_some(value));
    if let Some(slug) = gh {
        let fields: Vec<_> = slug.split('/').collect();
        if fields.len() != 2 || fields.iter().any(|f| f.is_empty() || *f == "." || *f == ".."
            || !f.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))) {
            return Err("expected a GitHub owner/repository".into());
        }
        return Ok(format!("https://github.com/{}", slug.to_ascii_lowercase()));
    }
    if !value.starts_with("https://") || value[8..].is_empty() || value.chars().any(char::is_whitespace) {
        return Err("expected an HTTPS repository URL or a GitHub owner/repository".into());
    }
    Ok(value.to_owned())
}

impl Source {
    pub(super) fn new(repo: &str, revision: &str, url: Option<String>) -> Result<Self> {
        if !exact_commit(revision) { return Err("expected a full commit ID".into()); }
        let repository = repository(repo)?;
        Ok(Self { url: url.unwrap_or_else(|| repository.clone()), repository, revision: revision.to_ascii_lowercase() })
    }
    fn matches(&self, repo: &str, revision: &str) -> bool {
        repository(repo).is_ok_and(|r| r == self.repository) && revision.eq_ignore_ascii_case(&self.revision)
    }
}

#[derive(Serialize)]
pub(super) struct Bundle {
    format: &'static str,
    source: Source,
    claims: Vec<Claim>,
    checks: Vec<Check>,
    requests: Vec<Value>,
    decisions: Vec<Value>,
    warnings: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    metrics: Option<Value>,
    assessments: BTreeMap<String, Assessment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    forge: Option<Value>,
    #[serde(rename="recordStore", skip_serializing_if = "Option::is_none")]
    pub(super) record_store: Option<Value>,
    publications: Vec<Value>,
}

impl Bundle {
    pub(super) fn new(source: Source) -> Self {
        Self { format: FORMAT, source, claims: vec![], checks: vec![], requests: vec![],
            decisions: vec![], warnings: vec![], assessments: BTreeMap::new(), forge: None,
            record_store: None, publications: vec![], metrics: None }
    }

    pub(super) fn include(&mut self, set: RecordSet) -> Result<()> {
        let mut omitted = 0;
        for check in set.checks.values() {
            if self.source.matches(&check.repository, &check.commit) {
                let claim = set.claims.get(&check.claim)
                    .ok_or_else(|| format!("{} references missing claim {}", check.id, check.claim))?;
                self.assessments.insert(check.id.clone(), project_record::assess(claim, check).map_err(problem)?);
                self.checks.push(check.clone());
            } else { omitted += 1; }
        }
        for claim in set.claims.into_values() {
            if self.source.matches(&claim.repository, &claim.commit) {
                self.claims.push(claim);
            } else { omitted += 1; }
        }
        if self.claims.is_empty() {
            self.warnings.push("No explicit project claim at the selected repository revision.".into());
        }
        if omitted > 0 {
            self.warnings.push(format!("{omitted} records outside the selected repository revision were omitted."));
        }
        Ok(())
    }

    pub(super) fn exchange(&mut self, path: Option<&Path>) -> Result<()> {
        let Some(path) = path else { return Ok(()) };
        self.exchange_value(serde_json::from_reader(fs::File::open(path)?)?)
    }

    pub(super) fn exchange_value(&mut self, value: Value) -> Result<()> {
        #[derive(Deserialize)]
        struct Exchange {
            format: String, source: Source, requests: Vec<Value>, decisions: Vec<Value>,
            #[serde(default)] warnings: Vec<String>,
            metrics: Option<Value>,
        }
        let exchange: Exchange = serde_json::from_value(value)?;
        if exchange.format != FORMAT || !self.source.matches(&exchange.source.repository, &exchange.source.revision) {
            return Err("exchange belongs to another repository, revision or format".into());
        }
        for row in exchange.requests.iter().chain(&exchange.decisions) {
            let repo = row.get("repository").and_then(Value::as_str).ok_or("exchange row missing repository")?;
            let revision = row.get("revision").and_then(Value::as_str).ok_or("exchange row missing revision")?;
            if !self.source.matches(repo, revision) { return Err("exchange row outside selected revision".into()); }
        }
        if let Some(metrics) = exchange.metrics {
            if metrics["format"] != "typeset-exchange-metrics/v1" ||
                metrics["visibleRequests"].as_u64() != Some(exchange.requests.len() as u64) {
                return Err("exchange measurements differ from the visible request collection".into());
            }
            self.metrics = Some(metrics);
        }
        self.requests = exchange.requests;
        self.decisions = exchange.decisions;
        self.warnings.extend(exchange.warnings);
        Ok(())
    }

    fn submission(&mut self, set: &mut RecordSet, kind: &str, id: u64, author: Option<&Account>, url: &str, body: &str) -> Result<()> {
        let mut ids = Vec::new();
        // An explicitly marked fenced block carries exactly one record. Ordinary PR
        // prose remains with the forge and cannot silently become a portable assertion.
        let mut lines = body.lines();
        while let Some(line) = lines.next() {
            let trimmed = line.trim_end();
            let fence = trimmed.bytes().take_while(|b| *b == 96).count();
            if fence < 3 { continue; }
            let delimiter = &trimmed[..fence];
            let kind = trimmed[fence..].trim();
            let mut block = Vec::new();
            let mut closed = false;
            for text in lines.by_ref() {
                if text.trim_end().len() >= fence && text.trim_end().bytes().all(|b| b == 96) {
                    closed = true;
                    break;
                }
                if kind == "typeset-record" { block.push(text); }
            }
            if kind != "typeset-record" { continue; }
            if !closed {
                return Err(format!("unterminated {delimiter}typeset-record block at {url}").into());
            }
            let record = project_record::parse(&block.join("\n")).map_err(|errors| format!("{url}: {}", errors.join("\n")))?;
            let (repo, revision) = match &record {
                Record::Claim(c) => (&c.repository, &c.commit),
                Record::Check(c) => (&c.repository, &c.commit),
            };
            if !self.source.matches(repo, revision) { continue; }
            ids.push(record.id().to_owned());
            publication::insert(set, record)?;
        }
        if !ids.is_empty() {
            self.publications.push(json!({"id":id,"kind":kind,"url":url,"account":author.map(|a| &a.login),
                "accountId":author.map(|a| a.id),"recordIds":ids}));
        }
        Ok(())
    }
}

pub(super) fn from_snapshot(snapshot: Snapshot, mut set: RecordSet) -> Result<Bundle> {
    let source = Source::new(&snapshot.repository, &snapshot.selected_sha, Some(snapshot.html_url.clone()))?;
    let mut bundle = Bundle::new(source);
    bundle.submission(&mut set, "pull", snapshot.pull_id, snapshot.author.as_ref(), &snapshot.html_url, snapshot.body.as_deref().unwrap_or(""))?;
    for row in &snapshot.issue_comments {
        bundle.submission(&mut set, "comment", row.id, row.user.as_ref(), &row.html_url, &row.body)?;
    }
    for row in &snapshot.reviews {
        bundle.submission(&mut set, "review", row.id, row.user.as_ref(), &row.html_url, row.body.as_deref().unwrap_or(""))?;
    }
    for row in &snapshot.inline_comments {
        bundle.submission(&mut set, "inline-comment", row.id, row.user.as_ref(), &row.html_url, &row.body)?;
    }
    let problems = set.link_problems();
    if !problems.is_empty() { return Err(problem(problems)); }
    let runs: Vec<_> = snapshot.check_runs.iter().map(|run| json!({
        "id":run.id,"name":run.name,"status":run.status,"conclusion":run.conclusion,
        "url":run.html_url,"startedAt":run.started_at,"completedAt":run.completed_at
    })).collect();
    bundle.forge = Some(json!({"number":snapshot.number, "title":snapshot.title,
        "repositoryId":snapshot.repository_id,"pullId":snapshot.pull_id,
        "head":snapshot.head_sha, "merge":snapshot.merge_commit_sha, "merged":snapshot.merged,
        "updatedAt":snapshot.updated_at, "checkRuns":runs}));
    bundle.include(set)?;
    Ok(bundle)
}
