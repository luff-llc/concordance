//! Project-file operations shared by the CLI and offline consumers.
mod archive;
mod authoring;
mod bundle;
mod exchange;
mod forge_store;
mod packet;
mod participant;
mod publication;

use crate::project_github_source::Revision;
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
    /// Work an addressed Galley request in an enrolled project, through the CLI or stdio MCP.
    Participant(participant::ParticipantArgs),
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
        #[arg(long, conflicts_with = "galley_project")] exchange: Option<PathBuf>,
        /// Refresh Galley through this saved project binding. Requires an exact expected revision.
        #[arg(long, requires = "expect")] galley_project: Option<String>,
        #[arg(long, requires = "galley_project")] galley_agent: Option<String>,
    },
    /// Inspect a Galley request addressed to this participant.
    Request { message: String, #[arg(long)] project: String, #[arg(long)] agent: Option<String> },
    /// Publish an immutable check and return its digest to the addressed Galley request.
    Return { check: PathBuf, #[arg(long)] project: String, #[arg(long)] agent: Option<String>,
        #[arg(long)] message: String, #[arg(long)] repository: String,
        #[arg(long, default_value="typeset-records")] branch: String },
    /// Publish one immutable record to an existing, explicitly selected evidence branch.
    Publish { file: PathBuf, #[arg(long)] repository: String, #[arg(long)] branch: String },
    /// Export the original YAML record bytes plus any detached SSH signatures.
    Archive { directory: PathBuf },
    /// Prepare selected finish conditions and their evidence for the Typeset records desk.
    Packet(packet::Args),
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
        ProjectCommand::Participant(args) => participant::run(args),
        ProjectCommand::Check(args) => authoring::check(args),
        ProjectCommand::Bundle { records, repository, revision, url, exchange } => {
            let source = bundle::Source::new(&repository, &revision, url)?;
            let mut bundle = bundle::Bundle::new(source);
            bundle.include(load(&records)?)?;
            bundle.exchange(exchange.as_deref())?;
            emit(&bundle)
        }
        ProjectCommand::Github { repository, number, revision, expect, record_branch, records, exchange, galley_project, galley_agent } => {
            let selection = match revision {
                Selection::Auto => Revision::Auto,
                Selection::Head => Revision::Head,
                Selection::Merge => Revision::Merge,
            };
            let galley = galley_project.as_deref().map(|project| exchange::Galley { project, agent: galley_agent.as_deref() });
            emit(&exchange::collect(&repository, number, selection, expect.as_deref(), record_branch.as_deref(),
                records.as_deref(), exchange.as_deref(), galley.as_ref())?)
        }
        ProjectCommand::Request { message, project, agent } => {
            let galley = exchange::Galley { project: &project, agent: agent.as_deref() };
            let request = galley.request(&message)?;
            galley.addressed(&request)?;
            emit(&serde_json::json!({"request":request}))
        }
        ProjectCommand::Return { check, project, agent, message, repository, branch } => {
            let galley = exchange::Galley { project: &project, agent: agent.as_deref() };
            emit(&exchange::return_check(&check, &repository, &branch, &message, &galley)?)
        }
        ProjectCommand::Publish { file, repository, branch } => emit(&forge_store::publish(&file, &repository, &branch)?),
        ProjectCommand::Archive { directory } => emit(&archive::Archive::collect(&directory)?),
        ProjectCommand::Packet(args) => packet::run(args),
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
