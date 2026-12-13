//! Rebuild one edited copy and compare it to a passing baseline.
use super::*;
use std::process::Command;
fn probe(
    judge: &Path,
    subject: &Path,
    root: &Path,
    catalog: &Path,
    id: &str,
    extra: &[String],
) -> Result<bool> {
    let output = Command::new(judge)
        .args(["chain", "run"])
        .arg(catalog)
        .args(["--chain", id, "--format", "json"])
        .arg("--run-exe")
        .arg(subject)
        .args(extra)
        .current_dir(root)
        .output()?;
    if !matches!(output.status.code(), Some(0 | 1)) {
        return Err(format!(
            "chain runner error: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    let runs: Vec<Value> = serde_json::from_slice(&output.stdout)?;
    if runs.is_empty() {
        return Err("missing chain results".into());
    }
    let mut passed = true;
    for run in &runs {
        if run["chain"] != id {
            return Err("unexpected chain in judge report".into());
        }
        let rows = run["steps"].as_array().ok_or("invalid judge report")?;
        if rows.is_empty() {
            return Err("no steps ran".into());
        }
        if let Some(f) = rows.iter().find(|s| s["passed"] == false) {
            eprintln!("step {}: {}", f["step"], f["error"]);
        }
        passed &= rows.iter().all(|row| row["passed"] == true);
    }
    if passed != output.status.success() {
        return Err("judge exit status disagrees with its step report".into());
    }
    Ok(passed)
}
pub fn mutate(
    catalog: &Path,
    id: &str,
    replace: &str,
    judge: Option<&Path>,
    extra: &[String],
) -> Result<bool> {
    let judge = match judge {
        Some(path) if path.components().count() == 1 => {
            transport::resolve_executable(path.to_str().ok_or("invalid judge name")?)?
        }
        Some(path) => path.canonicalize()?,
        None => std::env::current_exe()?,
    };
    let mut parts = replace.splitn(3, ':');
    let filename = parts.next().ok_or("expected FILE:OLD:NEW")?;
    let old = parts
        .next()
        .filter(|s| !s.is_empty())
        .ok_or("missing OLD")?;
    let new = parts.next().ok_or("missing NEW")?;
    if old == new {
        return Err("replacement is identical".into());
    }
    let catalog = catalog.canonicalize()?;
    let git_exe = transport::resolve_executable("git")?;
    let root = PathBuf::from(super::record::git(
        &git_exe,
        &catalog,
        &["rev-parse", "--show-toplevel"],
    )?);
    let temp = Temp::new()?;
    let copied = temp.0.join(catalog.strip_prefix(&root)?);
    let files = super::record::git(
        &git_exe,
        &root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    )?;
    for name in files.split('\0').filter(|s| !s.is_empty()) {
        let src = relative(&root, name)?;
        if !src.try_exists()? {
            continue;
        }
        if !src.is_file() {
            return Err(format!("expected source file {name}").into());
        }
        let dst = relative(&temp.0, name)?;
        fs::create_dir_all(dst.parent().ok_or("missing parent")?)?;
        fs::copy(src, dst)?;
    }
    let path = relative(&temp.0, filename)?;
    // Fixture containment and nested commands must see the root of this copy.
    super::record::git(&git_exe, &temp.0, &["init", "-q"])?;
    let src = fs::read_to_string(&path)?;
    if src.matches(old).count() != 1 {
        return Err("OLD must occur exactly once".into());
    }
    // Cargo embeds the manifest path in test binaries. Each source copy needs its
    // own build directory, including when the caller supplies a shared lane.
    let base = match std::env::var_os("CARGO_TARGET_DIR") {
        Some(dir) => std::path::absolute(dir)?,
        None => temp.0.clone(),
    };
    let target = Temp::under(&base)?;
    if !probe(
        &judge,
        &build(&temp.0, &target.0)?,
        &temp.0,
        &copied,
        id,
        extra,
    )? {
        return Err("baseline chain failed".into());
    }
    fs::write(path, src.replacen(old, new, 1))?;
    let caught = !probe(
        &judge,
        &build(&temp.0, &target.0)?,
        &temp.0,
        &copied,
        id,
        extra,
    )?;
    println!("{}", if caught { "caught" } else { "survived" });
    Ok(caught)
}

fn build(root: &Path, target: &Path) -> Result<PathBuf> {
    let build = Command::new("cargo")
        .args([
            "build",
            "--locked",
            "--bin",
            "concordance",
            "--message-format=json-render-diagnostics",
        ])
        .env("CARGO_TARGET_DIR", target)
        .current_dir(root)
        .output()?;
    if !build.status.success() {
        return Err(format!(
            "mutant build failed: {}",
            String::from_utf8_lossy(&build.stderr)
        )
        .into());
    }
    let exe = String::from_utf8(build.stdout)?
        .lines()
        .filter_map(|s| serde_json::from_str::<Value>(s).ok())
        .find_map(|v| v["executable"].as_str().map(PathBuf::from))
        .ok_or("missing mutant binary")?;
    Ok(exe)
}
