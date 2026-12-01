//! Compose portable records from declarations and first-hand observations.
use super::problem;
use crate::project_record::{self as record, Attribution, Author, AuthorKind, Check, Claim, Environment,
    Evidence, EvidenceKind, Outcome, Requirement, Source, Step, Unit, UnitResult};
use crate::Result;
use clap::{Args, ValueEnum};
use serde::Deserialize;
use std::path::PathBuf;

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
    /// Required method for a passing unit, for example --requires walkthrough=journey.
    #[arg(long)] requires: Vec<String>,
    #[command(flatten)] attribution: AttributionArgs,
    /// A source URL for the original assertion. Repeat for additional references.
    #[arg(long)] source: Vec<String>,
    #[arg(long)] supersedes: Option<String>,
}

#[derive(Args)]
struct AttributionArgs {
    #[arg(long)] principal: String,
    #[arg(long)] author: String,
    #[arg(long, value_enum)] kind: Actor,
    #[arg(long)] harness: Option<String>,
    #[arg(long)] model: Option<String>,
    #[arg(long)] delegator: Option<String>,
    #[arg(long)] source_system: String,
    #[arg(long)] source_account: String,
}

impl AttributionArgs {
    fn into_record(self) -> Attribution {
        let kind = match self.kind {
            Actor::Agent => AuthorKind::Agent, Actor::Automation => AuthorKind::Automation,
            Actor::Human => AuthorKind::Human,
        };
        Attribution { principal:self.principal, author:Author {kind, id:self.author},
            harness:self.harness, model:self.model, delegator:self.delegator,
            source:Source {system:self.source_system, account:self.source_account} }
    }
}

pub(super) fn claim(args: ClaimArgs) -> Result<()> {
    let mut units = Vec::new();
    for raw in args.unit {
        let (id, statement) = raw.split_once('=').ok_or("unit must be ID=STATEMENT")?;
        units.push(Unit { id: id.to_owned(), statement: statement.to_owned(), requires: vec![] });
    }
    for raw in args.requires {
        let (id, method) = raw.split_once('=').ok_or("requires must be UNIT=capture or UNIT=journey")?;
        let unit = units.iter_mut().find(|unit| unit.id == id).ok_or("requirement names an unknown unit")?;
        unit.requires.push(match method {
            "capture" => Requirement::Capture, "journey" => Requirement::Journey,
            _ => return Err("unknown unit requirement".into()),
        });
    }
    let sources = args.source.into_iter().map(|reference| Evidence { kind: EvidenceKind::Url, reference,
        entry: None, platform: None, event: None, sha256: None, note: None }).collect();
    let claim = Claim { record: "claim".into(), version: 1, id:args.id, repository:args.repository,
        commit:args.revision, at:args.at, statement:args.statement, supersedes:args.supersedes,
        attribution:args.attribution.into_record(),
        units, sources, notes:None };
    let yaml = serde_yaml::to_string(&claim)?;
    record::parse(&yaml).map_err(problem)?;
    print!("{yaml}");
    Ok(())
}

#[derive(Args)]
pub(super) struct CheckArgs {
    /// New immutable check ID.
    id: String,
    /// Original claim from the project store.
    #[arg(long)] claim: PathBuf,
    /// YAML or JSON containing the observed environment and one entry per observed unit.
    #[arg(long)] observations: PathBuf,
    #[arg(long)] at: String,
    #[command(flatten)] attribution: AttributionArgs,
    #[arg(long)] supersedes: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Observations {
    environment: Environment,
    units: Vec<ObservedUnit>,
    notes: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ObservedUnit {
    unit: String,
    #[serde(default)] steps: Vec<Step>,
    #[serde(default)] evidence: Vec<Evidence>,
    reason: Option<String>,
    notes: Option<String>,
    environment: Option<Environment>,
}

pub(super) fn check(args: CheckArgs) -> Result<()> {
    let record::Record::Claim(claim) = record::load(args.claim).map_err(problem)? else {
        return Err("expected an original claim file".into());
    };
    let observed: Observations = serde_yaml::from_reader(std::fs::File::open(args.observations)?)?;
    let check = compose_check(&claim, args.id, args.at, args.attribution.into_record(), args.supersedes, observed)?;
    print!("{}", serde_yaml::to_string(&check)?);
    Ok(())
}

/// Both the CLI and a bound participant derive unit outcomes from the same observations.
pub(super) fn compose_check(
    claim: &Claim, id: String, at: String, attribution: Attribution, supersedes: Option<String>,
    observed: Observations,
) -> Result<Check> {
    let units = observed.units.into_iter().map(|row| UnitResult {
        outcome:Outcome::combine(row.steps.iter().map(|step| Outcome::from(step.outcome))),
        unit:row.unit, steps:row.steps, environment:row.environment,
        evidence:row.evidence, reason:row.reason, notes:row.notes,
    }).collect();
    let check = Check { record:"check".into(), version:1, id, supersedes,
        claim:claim.id.clone(), repository:claim.repository.clone(), commit:claim.commit.clone(),
        at, attribution, environment:observed.environment,
        units, notes:observed.notes };
    let yaml = serde_yaml::to_string(&check)?;
    record::parse(&yaml).map_err(problem)?;
    record::assess(claim, &check).map_err(problem)?;
    Ok(check)
}
