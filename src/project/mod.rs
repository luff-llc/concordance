//! Project-file operations shared by the CLI and offline consumers.
mod archive;
mod authoring;
mod bundle;
mod forge_store;
mod publication;

use crate::project_github_source::{self as github, Revision};
use crate::project_record::{self as records, RecordSet};
use crate::Result;
use clap::{Args, Subcommand, ValueEnum};
use serde::Serialize;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Args)]
pub struct ProjectArgs {
    #[command(subcommand)]
    action: ProjectCommand,
}

#[derive(Subcommand)]
enum ProjectCommand {
    /// Compose a revision-bound claim with named units and explicit attribution.
    Claim(authoring::ClaimArgs),
    /// Compose a check for an existing claim using only observations the participant supplies.
    Check(authoring::CheckArgs),
    /// Export one revision from an offline directory of claims and checks.
    Bundle {
        records: PathBuf,
        #[arg(long)] repository: String,
        #[arg(long)] revision: String,
        #[arg(long)] url: Option<String>,
        /// Merge the requests and decisions from an exported Galley exchange.
        #[arg(long)] exchange: Option<PathBuf>,
    },
    /// Collect exact-revision GitHub facts and explicitly marked project records.
    Github {
        /// GitHub owner/repository.
        repository: String,
        /// Pull request number.
        number: u32,
        #[arg(long, value_enum, default_value = "auto")] revision: Selection,
        /// Refuse a moved source before emitting the bundle.
        #[arg(long)] expect: Option<String>,
        /// Also collect published records from this evidence branch at a pinned tree.
        #[arg(long)] record_branch: Option<String>,
        /// Additional local project record directory to include.
        #[arg(long)] records: Option<PathBuf>,
        #[arg(long)] exchange: Option<PathBuf>,
    },
    /// Publish one immutable record to an existing, explicitly selected evidence branch.
    Publish { file: PathBuf, #[arg(long)] repository: String, #[arg(long)] branch: String },
    /// Export the original YAML record bytes plus any detached SSH signatures.
    Archive { directory: PathBuf },
    /// Restore a record archive into a new project directory.
    Restore { archive: PathBuf, destination: PathBuf },
    /// Append a claim or check to a project. Retrying identical bytes is idempotent.
    Put { directory: PathBuf, record: PathBuf },
    /// Print a validated record as the same JSON object used by the project bundle.
    Read { record: PathBuf },
    /// Inspect a single check against its claim and show each unit's coverage.
    Assess { claim: PathBuf, check: PathBuf },
    /// Sign an original record with a locally controlled SSH key, printing its signature.
    Sign { record: PathBuf, #[arg(long)] key: PathBuf },
    /// Assess a pair and authenticate the two independently delegated signers.
    AttestedPair {
        directory: PathBuf, claim: PathBuf, check: PathBuf,
        #[arg(long)] claim_signature: PathBuf, #[arg(long)] check_signature: PathBuf,
        #[arg(long)] policy: PathBuf, #[arg(long)] policy_revision: String,
    },
    /// Inspect a record's detached OpenSSH signature against a separately chosen policy.
    Signer {
        directory: PathBuf,
        record: PathBuf,
        signature: PathBuf,
        #[arg(long)] policy: PathBuf,
        #[arg(long)] policy_revision: String,
    },
}

#[derive(Clone, ValueEnum)]
enum Selection { Auto, Head, Merge }

fn problem(errors: Vec<String>) -> Box<dyn std::error::Error + Send + Sync> {
    errors.join("\n").into()
}

fn emit(value: &impl Serialize) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, value)?;
    writeln!(out)?;
    Ok(())
}

fn load(path: &Path) -> Result<RecordSet> {
    RecordSet::load(path).map_err(problem)
}

pub fn run(args: ProjectArgs) -> Result<()> {
    match args.action {
        ProjectCommand::Claim(args) => authoring::claim(args),
        ProjectCommand::Check(args) => authoring::check(args),
        ProjectCommand::Bundle { records, repository, revision, url, exchange } => {
            let source = bundle::Source::new(&repository, &revision, url)?;
            let mut bundle = bundle::Bundle::new(source);
            bundle.include(load(&records)?)?;
            bundle.exchange(exchange.as_deref())?;
            emit(&bundle)
        }
        ProjectCommand::Github { repository, number, revision, expect, record_branch, records, exchange } => {
            let selection = match revision {
                Selection::Auto => Revision::Auto,
                Selection::Head => Revision::Head,
                Selection::Merge => Revision::Merge,
            };
            let snapshot = github::fetch(&repository, number, selection)?;
            if expect.is_some_and(|sha| !sha.eq_ignore_ascii_case(&snapshot.selected_sha)) {
                return Err(format!("PR selected a different revision: {}", snapshot.selected_sha).into());
            }
            let mut set = records.as_deref().map(load).transpose()?.unwrap_or_default();
            let publication = record_branch.map(|branch| {
                forge_store::collect(&mut set, &repository, &snapshot.selected_sha, &branch)
                    .map(|revision| serde_json::json!({"branch":branch, "revision":revision}))
            }).transpose()?;
            let mut bundle = bundle::from_snapshot(snapshot, set)?;
            bundle.record_store = publication;
            bundle.exchange(exchange.as_deref())?;
            emit(&bundle)
        }
        ProjectCommand::Publish { file, repository, branch } => emit(&forge_store::publish(&file, &repository, &branch)?),
        ProjectCommand::Archive { directory } => emit(&archive::Archive::collect(&directory)?),
        ProjectCommand::Restore { archive, destination } => {
            println!("{}", archive::restore(&archive, &destination)?.display());
            Ok(())
        }
        ProjectCommand::Put { directory, record } => {
            let path = publication::put(&directory, &fs::read(&record)?)?;
            println!("{}", path.display());
            Ok(())
        }
        ProjectCommand::Read { record } => match records::load(record).map_err(problem)? {
            records::Record::Claim(row) => emit(&row),
            records::Record::Check(row) => emit(&row),
        },
        ProjectCommand::Assess { claim, check } => {
            let records::Record::Claim(claim) = records::load(claim).map_err(problem)? else {
                return Err("first path must identify a claim".into());
            };
            let records::Record::Check(check) = records::load(check).map_err(problem)? else {
                return Err("second path must identify a check".into());
            };
            emit(&records::assess(&claim, &check).map_err(problem)?)
        }
        ProjectCommand::Sign { record, key } => publication::sign(&record, &key),
        ProjectCommand::AttestedPair { directory, claim, check, claim_signature, check_signature, policy, policy_revision } =>
            emit(&publication::attested_pair(&directory,&claim,&check,&claim_signature,&check_signature,&policy,&policy_revision)?),
        ProjectCommand::Signer { directory, record, signature, policy, policy_revision } =>
            emit(&publication::signer(&directory, &record, &signature, &policy, &policy_revision)?),
    }
}
