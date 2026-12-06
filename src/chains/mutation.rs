//! Rebuild one edited copy and compare it to a passing baseline.
use super::*;
use std::process::Command;
fn probe(exe: &Path, root: &Path, catalog: &Path, id: &str, extra: &[String]) -> Result<bool> {
    let output = Command::new(exe)
        .args(["chain", "run"])
        .arg(catalog)
        .args(["--chain", id, "--format", "json"])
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
    let steps = runs
        .first()
        .filter(|r| r["chain"] == id)
        .and_then(|r| r["steps"].as_array())
        .ok_or("missing chain results")?;
    if steps.is_empty() {
        return Err("no steps ran".into());
    }
    if let Some(f) = steps.iter().find(|s| s["passed"] == false) {
        eprintln!("step {} {}: {}", f["step"], f["invocation"], f["error"]);
    }
    Ok(output.status.success())
}
pub fn mutate(catalog: &Path, id: &str, replace: &str, extra: &[String]) -> Result<bool> {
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
    let root = PathBuf::from(super::record::git(
        &catalog,
        &["rev-parse", "--show-toplevel"],
    )?);
    let temp = Temp::new()?;
    let copied = temp.0.join(catalog.strip_prefix(&root)?);
    let files = super::record::git(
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
    if !probe(&build(&temp.0, &target.0)?, &temp.0, &copied, id, extra)? {
        return Err("baseline chain failed".into());
    }
    fs::write(path, src.replacen(old, new, 1))?;
    let caught = !probe(&build(&temp.0, &target.0)?, &temp.0, &copied, id, extra)?;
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
