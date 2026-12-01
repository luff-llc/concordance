//! One enrolled participant, one PR head and one project-controlled evidence destination.
mod mcp;

use super::authoring::{compose_check, Observations};
use super::exchange::{fingerprint, return_record, Galley};
use super::{emit, forge_store};
use crate::project_github_source as github;
use crate::project_record::{Attribution, Check, Claim};
use crate::{schema, Result};
use clap::{Args, Subcommand};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs::File;
use std::path::{Path, PathBuf};

#[derive(Args)]
pub(super) struct ParticipantArgs {
    /// Local configuration selected by the enrolled participant.
    #[arg(long)]
    binding: PathBuf,
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Read the next page of addressed work at the bound revision.
    Inbox { #[arg(long, default_value_t = 0)] after: u64 },
    /// Read a request, its named units and the original published claim.
    Show { message: String },
    /// Preview the check that the participant's supplied observations support.
    Draft(DraftArgs),
    /// Publish the previewed check and attach its content digest to the request.
    Return {
        #[command(flatten)] draft: DraftArgs,
        #[arg(long)] expect: String,
    },
    /// Serve this participant's scoped tools over newline-delimited stdio MCP.
    Mcp,
}

#[derive(Args)]
struct DraftArgs {
    message: String,
    /// Immutable check record ID.
    #[arg(long)] id: String,
    /// Original observation date (YYYY-MM-DD).
    #[arg(long)] at: String,
    /// Native Concordance observations document in JSON or YAML.
    #[arg(long)] observations: PathBuf,
    #[arg(long)] supersedes: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Binding {
    format: String,
    repository: String,
    pull: u32,
    revision: String,
    project: String,
    agent: String,
    actor: String,
    record_branch: String,
    attribution: Attribution,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Draft {
    message: String,
    check_id: String,
    date: String,
    observations: Observations,
    supersedes: Option<String>,
    expected_digest: Option<String>,
}

impl DraftArgs {
    fn read(self, expected_digest: Option<String>) -> Result<Draft> {
        Ok(Draft {
            message: self.message, check_id: self.id, date: self.at, supersedes: self.supersedes,
            observations: serde_yaml::from_reader(File::open(self.observations)?)?,
            expected_digest,
        })
    }
}

struct Request {
    row: Value,
    claim: Option<Claim>,
    units: BTreeSet<String>,
    missing: Vec<String>,
    store: String,
}

impl Binding {
    fn read(path: &Path) -> Result<Self> {
        let config: Self = serde_json::from_reader(File::open(path)?)?;
        if config.format != "typeset-participant/v1" || config.pull == 0 ||
            config.revision.len() != 40 || !schema::exact_commit(&config.revision) ||
            config.revision.bytes().any(|b| b.is_ascii_uppercase()) {
            return Err("binding needs a GitHub PR number and full lowercase head commit".into());
        }
        if forge_store::checked_slug(&config.repository)? != config.repository || config.repository.starts_with('-') {
            return Err("binding repository must be a GitHub owner/repository".into());
        }
        for selector in [&config.project, &config.agent, &config.actor] {
            if selector.trim().is_empty() || selector.starts_with('-') || selector.chars().any(char::is_control) {
                return Err("invalid project, agent or actor selector in binding".into());
            }
        }
        Ok(config)
    }

    fn galley(&self) -> Galley<'_> {
        Galley { project: &self.project, agent: Some(&self.agent) }
    }

    fn owns_subject(&self, row: &Value) -> bool {
        row["to"].as_str() == Some(self.actor.as_str()) &&
            row["revision"].as_str() == Some(self.revision.as_str()) &&
            row["repository"].as_str().is_some_and(|r| {
                forge_store::checked_slug(r).is_ok_and(|slug| slug.eq_ignore_ascii_case(&self.repository))
            })
    }

    fn inbox(&self, after: u64) -> Result<Value> {
        let page = self.galley().call("inbox", &json!({"pages":1, "after":after}))?;
        if page["actor"].as_str() != Some(self.actor.as_str()) {
            return Err("the saved Galley identity differs from the bound participant".into());
        }
        let rows = page["requests"].as_array().ok_or("missing Galley inbox page")?;
        let requests: Vec<_> = rows.iter().filter(|r| self.owns_subject(r)).collect();
        let complete = page["complete"].as_bool().ok_or("inbox is missing its completion flag")?;
        let next = page.get("next").ok_or("inbox is missing its cursor")?;
        if !(complete && next.is_null() || !complete && next.as_u64().is_some_and(|n| n > after)) {
            return Err("Galley returned an invalid continuation cursor".into());
        }
        Ok(json!({"actor":self.actor, "repository":self.repository, "revision":self.revision,
            "requests":requests, "next":next, "complete":complete}))
    }

    fn request(&self, message: &str) -> Result<Request> {
        // A sender can also read a message. Confirm the saved identity before disclosing the row.
        self.inbox(0)?;
        let row = self.galley().request(message)?;
        if row["id"].as_str() != Some(message) || !self.owns_subject(&row) {
            return Err("request is outside the bound actor, repository or revision".into());
        }
        let claim_id = row["claim"].as_str().filter(|v| schema::valid_record_id(v))
            .ok_or("request has no valid claim ID")?;
        let raw_units = row["units"].as_array().ok_or("request is missing its units")?;
        let mut units = BTreeSet::new();
        for value in raw_units {
            let id = value.as_str().filter(|id| schema::valid_slug(id)).ok_or("invalid requested unit")?;
            if !units.insert(id.to_owned()) { return Err("request contains duplicate units".into()); }
        }
        if units.is_empty() { return Err("request is missing its units".into()); }
        let observed_head = github::fetch_head(&self.repository, self.pull)?;
        if observed_head != self.revision {
            return Err(format!("PR head moved to {observed_head}; the binding selects {}", self.revision).into());
        }
        let (store, claim) = forge_store::claim_at(&self.repository, &self.revision, &self.record_branch, claim_id)?;
        let missing = units.iter().filter(|id| {
            !claim.as_ref().is_some_and(|c| c.units.iter().any(|u| &u.id == *id))
        }).cloned().collect();
        Ok(Request { row, claim, units, missing, store })
    }

    fn show(&self, message: &str) -> Result<Value> {
        let request = self.request(message)?;
        Ok(json!({"request":request.row, "claim":request.claim, "missingUnits":request.missing,
            "recordStore":{"branch":self.record_branch, "revision":request.store}}))
    }

    fn prepare(&self, draft: Draft, publish: bool) -> Result<Value> {
        if publish != draft.expected_digest.is_some() {
            return Err("return requires the digest from draft; draft accepts no expected digest".into());
        }
        let request = self.request(&draft.message)?;
        let claim = request.claim.as_ref().ok_or("the request claim has not been published on the evidence branch")?;
        if !request.missing.is_empty() { return Err("request includes units absent from the published claim".into()); }
        let check: Check = compose_check(claim, draft.check_id, draft.date,
            self.attribution.clone(), draft.supersedes, draft.observations)?;
        let observed: BTreeSet<_> = check.units.iter().map(|unit| unit.unit.clone()).collect();
        if observed != request.units || check.units.len() != observed.len() {
            return Err("supply every requested unit exactly once, with a reason for any unit that did not run".into());
        }
        let value = serde_json::to_value(&check)?;
        let digest = fingerprint(&value)?;
        if let Some(expected) = draft.expected_digest {
            if expected != digest { return Err("the check digest differs from the preview".into()); }
            return return_record(&check, &self.repository, &self.record_branch, &draft.message, &self.galley());
        }
        Ok(json!({"record":value, "digest":digest, "repository":self.repository,
            "branch":self.record_branch, "recordStoreRevision":request.store, "revision":self.revision,
            "message":draft.message, "recipient":self.actor}))
    }
}

pub(super) fn run(args: ParticipantArgs) -> Result<()> {
    let binding = Binding::read(&args.binding)?;
    let result = match args.action {
        Action::Inbox { after } => binding.inbox(after)?,
        Action::Show { message } => binding.show(&message)?,
        Action::Draft(args) => binding.prepare(args.read(None)?, false)?,
        Action::Return { draft, expect } => binding.prepare(draft.read(Some(expect))?, true)?,
        Action::Mcp => return mcp::serve(&binding),
    };
    emit(&result)
}
