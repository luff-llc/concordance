//! Compose a claim without hand-editing the interchange format.
use super::problem;
use crate::project_record::{self as record, Attribution, Author, AuthorKind, Claim, Evidence, EvidenceKind, Source, Unit};
use crate::Result;
use clap::{Args, ValueEnum};

#[derive(Clone, ValueEnum)]
enum Actor { Human, Agent, Automation }

#[derive(Args)]
pub(super) struct ClaimArgs {
    /// Immutable claim ID.
    id: String,
    #[arg(long)] repository: String,
    #[arg(long)] revision: String,
    /// YYYY-MM-DD when the claim was made.
    #[arg(long)] at: String,
    #[arg(long)] statement: String,
    /// One named unit per flag, such as --unit 'linux-package=Linux packaging succeeds'.
    #[arg(long, required = true)] unit: Vec<String>,
    #[arg(long)] principal: String,
    #[arg(long)] author: String,
    #[arg(long, value_enum)] kind: Actor,
    #[arg(long)] harness: Option<String>,
    #[arg(long)] model: Option<String>,
    #[arg(long)] delegator: Option<String>,
    #[arg(long)] source_system: String,
    #[arg(long)] source_account: String,
    /// A source URL for the original assertion. Repeat for additional references.
    #[arg(long)] source: Vec<String>,
    #[arg(long)] supersedes: Option<String>,
}

pub(super) fn claim(args: ClaimArgs) -> Result<()> {
    let mut units = Vec::new();
    for raw in args.unit {
        let (id, statement) = raw.split_once('=').ok_or("unit must be ID=STATEMENT")?;
        units.push(Unit { id: id.to_owned(), statement: statement.to_owned(), requires: vec![] });
    }
    let author_kind = match args.kind {
        Actor::Agent => AuthorKind::Agent, Actor::Automation => AuthorKind::Automation, Actor::Human => AuthorKind::Human,
    };
    let sources = args.source.into_iter().map(|reference| Evidence { kind: EvidenceKind::Url, reference,
        entry: None, platform: None, event: None, sha256: None, note: None }).collect();
    let claim = Claim { record: "claim".into(), version: 1, id:args.id, repository:args.repository,
        commit:args.revision, at:args.at, statement:args.statement, supersedes:args.supersedes,
        attribution:Attribution { principal:args.principal, author:Author {kind:author_kind, id:args.author},
            harness:args.harness, model:args.model, delegator:args.delegator,
            source:Source {system:args.source_system, account:args.source_account}},
        units, sources, notes:None };
    let yaml = serde_yaml::to_string(&claim)?;
    record::parse(&yaml).map_err(problem)?;
    print!("{yaml}");
    Ok(())
}
