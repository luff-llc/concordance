use clap::{Parser, ValueEnum};
use concordance::project_github_source::{self, Revision};
use concordance::Result;
use std::path::PathBuf;

#[derive(Clone, ValueEnum)]
enum Selection {
    Auto,
    Head,
    Merge,
}

#[derive(Parser)]
#[command(about = "Read a revision-bound GitHub PR snapshot or replay saved responses")]
struct Args {
    #[arg(
        long,
        requires = "pr",
        conflicts_with = "fixture",
        required_unless_present = "fixture"
    )]
    repo: Option<String>,
    #[arg(long, requires = "repo", conflicts_with = "fixture")]
    pr: Option<u32>,
    #[arg(long, value_enum, requires = "repo", conflicts_with = "fixture")]
    revision: Option<Selection>,
    #[arg(long)]
    fixture: Option<PathBuf>,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let snapshot = if let Some(directory) = args.fixture {
        project_github_source::replay(directory)?
    } else {
        let repo = args.repo.ok_or("missing --repo")?;
        let number = args.pr.ok_or("missing --pr")?;
        let revision = match args.revision {
            None | Some(Selection::Auto) => Revision::Auto,
            Some(Selection::Head) => Revision::Head,
            Some(Selection::Merge) => Revision::Merge,
        };
        project_github_source::fetch(&repo, number, revision)?
    };
    println!(
        "{} #{}: head {}, merge {}, selected {}; {} issue comments, {} reviews, {} inline comments, {} check runs",
        snapshot.repository,
        snapshot.number,
        snapshot.head_sha,
        snapshot.merge_commit_sha.as_deref().unwrap_or("none"),
        snapshot.selected_sha,
        snapshot.issue_comments.len(),
        snapshot.reviews.len(),
        snapshot.inline_comments.len(),
        snapshot.check_runs.len(),
    );
    Ok(())
}
