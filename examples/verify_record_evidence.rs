//! Inspect retained evidence under a caller-selected checkout, including unresolved citations.
use concordance::project_evidence::{EvidenceStatus, RecordCheckout};
use concordance::project_record::Record;
use concordance::Result;
use std::path::Path;
use std::process::ExitCode;

fn run(root: &Path, path: &str) -> Result<ExitCode> {
    let checkout = RecordCheckout::open(root)?;
    let record = checkout.load_record(path)?;
    let subject = match &record {
        Record::Claim(c) => &c.commit,
        Record::Check(c) => &c.commit,
    };
    println!("record checkout: {}", root.display());
    println!(
        "{} {} at subject commit {subject}",
        record.kind(),
        record.id()
    );
    let mut exit = ExitCode::SUCCESS;
    for finding in checkout.verify(&record) {
        let status = match finding.status {
            EvidenceStatus::Matched { bytes } => format!("matched ({bytes} bytes)"),
            EvidenceStatus::Unresolved(reason) => format!("unresolved locally ({reason})"),
            EvidenceStatus::Rejected(reason) => {
                exit = ExitCode::FAILURE;
                format!("rejected ({reason})")
            }
        };
        print!(
            "{}: {status}: {:?}",
            finding.location, finding.evidence.reference
        );
        if let Some(digest) = &finding.evidence.sha256 {
            print!(" sha256={digest}");
        }
        println!();
    }
    Ok(exit)
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (root, path) = match args.as_slice() {
        [root] => (root, "check.yaml"),
        [root, path] => (root, path.as_str()),
        _ => {
            eprintln!("usage: verify_record_evidence <record-checkout> [relative-record.yaml]");
            return ExitCode::from(2);
        }
    };
    run(Path::new(root), path).unwrap_or_else(|e| {
        eprintln!("error: {path}: {e}");
        ExitCode::FAILURE
    })
}
