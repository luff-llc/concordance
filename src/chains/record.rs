use super::runner::Run;
use super::*;
use serde_json::json;
use std::process::Command;
pub(super) fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let o = Command::new("git").args(args).current_dir(dir).output()?;
    if !o.status.success() {
        return Err(format!("git {args:?}: {}", String::from_utf8_lossy(&o.stderr)).into());
    }
    Ok(String::from_utf8(o.stdout)?
        .trim_end_matches('\n')
        .to_owned())
}
pub(super) struct Snapshot {
    pub root: PathBuf,
    commit: String,
    repo: String,
    clean: bool,
    /// For a dirty tree: what differs from HEAD, so the record names the code that ran.
    dirty: Option<String>,
}
pub(super) fn snapshot(dir: &Path) -> Result<Snapshot> {
    let root = PathBuf::from(git(dir, &["rev-parse", "--show-toplevel"])?);
    let repo =
        git(dir, &["remote", "get-url", "origin"]).unwrap_or_else(|_| root.display().to_string());
    let clean = git(dir, &["status", "--porcelain", "--untracked-files=all"])?.is_empty();
    let dirty = if clean {
        None
    } else {
        let diff = Command::new("git")
            .args(["diff", "HEAD", "--binary"])
            .current_dir(&root)
            .output()?;
        if !diff.status.success() {
            return Err("git diff HEAD failed".into());
        }
        let untracked = git(&root, &["ls-files", "--others", "--exclude-standard"])?;
        let untracked: Vec<_> = untracked.lines().collect();
        Some(format!(
            "dirty worktree: git diff HEAD --binary sha256 {:x}; untracked files: {}",
            Sha256::digest(&diff.stdout),
            if untracked.is_empty() {
                "none".to_owned()
            } else {
                untracked.join(", ")
            }
        ))
    };
    Ok(Snapshot {
        commit: git(dir, &["rev-parse", "HEAD"])?,
        clean,
        dirty,
        root,
        repo,
    })
}
pub(super) fn write(
    dest: &Path,
    s: Snapshot,
    runs: &[Run],
    who: &super::runner::Attribution,
) -> Result<()> {
    let by = who.by.as_deref().ok_or("--record requires --by")?;
    let exe = format!("{:x}", Sha256::digest(fs::read(std::env::current_exe()?)?));
    let date = crate::continuous::today();
    let mut units = Vec::new();
    for r in runs {
        let absolute = r.file.canonicalize()?;
        let file = absolute.strip_prefix(&s.root)?;
        let steps: Vec<_> = r
            .steps
            .iter()
            .map(|x| {
                let outcome = match x.passed {
                    Some(true) => "passed",
                    Some(false) => "failed",
                    None => "not-run",
                };
                let mut step = json!({
                    "method":"journey",
                    "journey":format!("{}#{}.{}",file.display(),r.chain,x.step),
                    "outcome":outcome,
                    "notes":format!("{} {}",x.invocation,x.error.as_deref().unwrap_or(""))
                });
                if x.passed.is_none() {
                    step["reason"] = json!("Earlier step failed");
                }
                step
            })
            .collect();
        units.push(json!({
            "unit":format!("chain-{}-{}",r.chain.replace('-',"--").replace('.',"-"),r.transport),
            "outcome":if r.steps.iter().any(|s|s.passed==Some(false)){"failed"}else{"passed"},
            "steps":steps,
            "notes":format!("{} via {}",r.chain,r.transport),
            "evidence":[{"kind":"file","ref":file,"sha256":r.sha256}]
        }));
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let mut doc = json!({
        "record":"check","version":1,"id":format!("interaction-chains.{stamp}"),
        "claim":"interaction-chains","repository":s.repo,"commit":s.commit,"at":date.trim(),
        "attribution":{
            "principal":who.principal.as_deref().unwrap_or(by),
            "author":{"kind":who.by_kind,"id":by},
            "harness":who.harness,"model":who.model,
            "source":{"system":"local","account":who.account}
        },
        "environment":{
            "os":std::env::consts::OS,"arch":std::env::consts::ARCH,"runner":"local",
            "clean_worktree":s.clean,
            "tools":{"concordance":env!("CARGO_PKG_VERSION"),"concordance-sha256":exe}
        },
        "units":units
    });
    if let Some(notes) = s.dirty {
        doc["environment"]["notes"] = json!(notes);
    }
    let yaml = serde_yaml::to_string(&doc)?;
    crate::project_record::parse(&yaml).map_err(|e| e.join("\n"))?;
    fs::write(dest, yaml)?;
    Ok(())
}
