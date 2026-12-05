//! Validate claim and check record files; every check is assessed against its claim, which
//! must be among the files given.
//!
//! `cargo run --locked --example validate_record -- claim.yaml check.yaml`
use concordance::project_record::{assess, load, Record};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let paths: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if paths.is_empty() {
        eprintln!("usage: validate_record <record.yaml>...");
        return ExitCode::from(2);
    }
    let mut failed = false;
    let mut claims = BTreeMap::new();
    let mut checks = Vec::new();
    let mut ids = BTreeSet::new();
    for path in &paths {
        let record = load(path);
        let path = path.display();
        if let Ok(record) = &record {
            if !ids.insert(record.id().to_owned()) {
                failed = true;
                eprintln!("error: {path}: duplicate record ID {}", record.id());
                continue;
            }
        }
        match record {
            Ok(Record::Claim(claim)) => {
                println!("ok: {path}: claim {}", claim.id);
                claims.insert(claim.id.clone(), claim);
            }
            Ok(Record::Check(check)) => checks.push((path.to_string(), check)),
            Err(problems) => {
                failed = true;
                for problem in problems {
                    eprintln!("error: {path}: {problem}");
                }
            }
        }
    }
    for (path, check) in checks {
        let Some(claim) = claims.get(&check.claim) else {
            failed = true;
            eprintln!(
                "error: {path}: claim {} is not among the files given",
                check.claim
            );
            continue;
        };
        match assess(claim, &check) {
            Ok(assessment) => {
                let units: Vec<String> = assessment
                    .units
                    .iter()
                    .map(|(unit, outcome)| format!("{unit} {outcome}"))
                    .collect();
                println!(
                    "ok: {path}: check {} of {}: {} ({}); independent: {}; observed: {}; verifies the claim: {}",
                    check.id,
                    claim.id,
                    assessment.outcome,
                    units.join(", "),
                    if assessment.independent { "yes" } else { "no" },
                    if assessment.observed { "yes" } else { "no (reported)" },
                    if assessment.verifies { "yes" } else { "no" },
                );
            }
            Err(problems) => {
                failed = true;
                for problem in problems {
                    eprintln!("error: {path}: {problem}");
                }
            }
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
