//! Produce the same portable project envelope read by the Typeset browser and offline reader.
use super::{bundle::Source, emit, problem};
use crate::{project_record::{self, Record}, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs::File, io::Read, path::{Path, PathBuf}};

#[derive(clap::Args)]
pub(super) struct Args {
    /// Participant snapshot or portable project bundle.
    bundle: PathBuf,
    /// The owner's explicit finish conditions for this repository and revision.
    #[arg(long)] goal: PathBuf,
    /// Include text of the selected requests, responses and decisions.
    #[arg(long)] include_exchange: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Goal {
    format: String,
    title: String,
    repository: String,
    revision: String,
    max_age_seconds: u32,
    criteria: Vec<Criterion>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Criterion {
    id: String,
    finish: String,
    claim: String,
    request: String,
    recipient: String,
    checker: String,
    units: Vec<String>,
    acceptors: Vec<String>,
}

const LIMIT: usize = 4 * 1024 * 1024; // The web reader's bundle limit.

fn input(path: &Path) -> Result<Value> {
    let mut bytes = Vec::new();
    File::open(path)?.take((LIMIT + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT { return Err("project document exceeds 4 MiB".into()); }
    Ok(serde_json::from_slice(&bytes)?)
}

fn distinct(rows: &[String]) -> bool {
    !rows.is_empty() && rows.iter().all(|s| !s.trim().is_empty())
        && rows.iter().collect::<BTreeSet<_>>().len() == rows.len()
}

fn validate_goal(goal: &Goal) -> Result<()> {
    if goal.format != "typeset-goal/v1" || goal.title.trim().is_empty() || goal.max_age_seconds == 0
        || goal.criteria.is_empty() { return Err("goal needs a title, a freshness limit and finish conditions".into()); }
    let mut ids = BTreeSet::new();
    for row in &goal.criteria {
        if [&row.id, &row.finish, &row.claim, &row.request, &row.recipient, &row.checker]
            .iter().any(|s| s.trim().is_empty()) || !ids.insert(&row.id)
            || !distinct(&row.units) || !distinct(&row.acceptors) {
            return Err("finish conditions need unique IDs, named units, participants and acceptors".into());
        }
    }
    Ok(())
}

fn rows<'a>(bundle: &'a Value, key: &str) -> Result<&'a Vec<Value>> {
    bundle[key].as_array().ok_or_else(|| format!("expected {key} collection").into())
}

fn str_at<'a>(row: &'a Value, key: &str) -> Result<&'a str> {
    row[key].as_str().filter(|s| !s.is_empty()).ok_or_else(|| format!("missing {key}").into())
}

fn selected_claims<'a>(bundle: &'a Value, goal: &'a Goal) -> Result<BTreeSet<&'a str>> {
    let mut selected: BTreeSet<_> = goal.criteria.iter().map(|c| c.claim.as_str()).collect();
    let mut links = std::collections::BTreeMap::<&str, Vec<&str>>::new();
    for row in rows(bundle,"claims")? {
        let id = str_at(row,"id")?;
        if let Some(before) = row["supersedes"].as_str() {
            links.entry(before).or_default().push(id);
            links.entry(id).or_default().push(before);
        }
    }
    let mut pending: Vec<_> = selected.iter().copied().collect();
    while let Some(id) = pending.pop() {
        for &neighbor in links.get(id).into_iter().flatten() {
            if selected.insert(neighbor) { pending.push(neighbor); }
        }
    }
    Ok(selected)
}

pub(super) fn run(args: Args) -> Result<()> {
    let goal: Goal = serde_json::from_value(input(&args.goal)?)?;
    validate_goal(&goal)?;
    let bundle = input(&args.bundle)?;
    let source = &bundle["source"];
    let scope = Source::new(str_at(source,"repository")?,str_at(source,"revision")?,None)?;
    let expected = Source::new(&goal.repository,&goal.revision,None)?;
    if bundle["format"] != "typeset-project/v1" || scope.repository != expected.repository || scope.revision != expected.revision {
        return Err("goal and project must name the same repository and exact revision".into());
    }
    let selected = selected_claims(&bundle,&goal)?;
    let requests: BTreeSet<_> = goal.criteria.iter().map(|r| r.request.as_str()).collect();
    let mut output = json!({"format":"typeset-project/v1","source":source,"goal":goal,
        "claims":[],"checks":[],"requests":[],"decisions":[], "disclosure":{"exchange":args.include_exchange}});
    let mut ids = BTreeSet::new();
    for (field, reference) in [("claims","id"),("checks","claim")] {
        let mut records = Vec::new();
        for row in rows(&bundle,field)? {
            if !selected.contains(str_at(row,reference)?) { continue; }
            let record = project_record::parse(&serde_json::to_string(row)?).map_err(problem)?;
            let (repo, revision) = match (&record,field) {
                (Record::Claim(r),"claims") => (&r.repository,&r.commit),
                (Record::Check(r),"checks") => (&r.repository,&r.commit),
                _ => return Err("record in wrong collection".into()),
            };
            let subject = Source::new(repo,revision,None)?;
            if subject.repository != scope.repository || subject.revision != scope.revision || !ids.insert(record.id().to_string()) {
                return Err("selected record has a conflicting subject or ID".into());
            }
            records.push(row);
        }
        output[field] = json!(records);
    }
    if args.include_exchange {
        for (field,key) in [("requests","id"),("decisions","requestId")] {
            let mut matches = Vec::new();
            for row in rows(&bundle,field)? {
                if !requests.contains(str_at(row,key)?) { continue; }
                let entry = Source::new(str_at(row,"repository")?,str_at(row,"revision")?,None)?;
                if entry.repository != scope.repository || entry.revision != scope.revision
                    || !selected.contains(str_at(row,"claim")?) { return Err("exchange is outside the selected subject".into()); }
                matches.push(row);
            }
            output[field] = json!(matches);
        }
    }
    if let Some(collection) = bundle.get("collection") {
        output["collection"] = json!({"method":collection["method"], "startedAtMs":collection["startedAtMs"],
            "finishedAtMs":collection["finishedAtMs"]});
    }
    let mut warnings = vec!["This packet contains only the selected claim histories. External evidence remains referenced."];
    if !args.include_exchange { warnings.push("The exporter withheld Galley correspondence and decisions."); }
    if bundle["warnings"].as_array().is_some_and(|rows| !rows.is_empty()) {
        warnings.push("The source snapshot carries additional limitations. Consult its owner before relying on it.");
    }
    output["warnings"] = json!(warnings);
    if serde_json::to_vec_pretty(&output)?.len() + 1 > LIMIT { return Err("selected packet exceeds the desk's 4 MiB limit".into()); }
    emit(&output)
}
