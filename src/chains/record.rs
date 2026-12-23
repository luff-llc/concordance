//! Evidence for an interaction-chain run. Compare both endpoints before publishing.
use super::runner::{Options, Run, Via};
use super::*;
use serde_json::json;
use std::io;

fn git_bytes(git_exe: &Path, dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let (mut command, _) = transport::executable_command(git_exe)?;
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("GIT_") {
            command.env_remove(name);
        }
    }
    let output = command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .current_dir(dir)
        .output()?;
    if !output.status.success() {
        return Err(format!("git {} failed", args.first().unwrap_or(&"command")).into());
    }
    Ok(output.stdout)
}

pub(super) fn git(git_exe: &Path, dir: &Path, args: &[&str]) -> Result<String> {
    Ok(String::from_utf8(git_bytes(git_exe, dir, args)?)?
        .trim_end_matches('\n')
        .to_owned())
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn file_digest(path: &Path) -> Result<String> {
    use cap_fs_ext::{ambient_authority, FollowSymlinks, OpenOptionsFollowExt, OpenOptionsSyncExt};
    use cap_primitives::fs::{open_ambient, OpenOptions};
    let mut file = open_ambient(
        path,
        OpenOptions::new()
            .read(true)
            .nonblock(true)
            .follow(FollowSymlinks::No),
        ambient_authority(),
    )?;
    if !file.metadata()?.is_file() {
        return Err("record input must be an ordinary file".into());
    }
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}

/// Keep an ordinary Git URL's host and repository path. Never store credentials,
/// query parameters or fragments. Unknown syntaxes still get a stable identity.
fn repository(remote: &str) -> String {
    let fallback = || format!("repository-sha256-{}", digest(remote.as_bytes()));
    if remote.contains(|c: char| c.is_whitespace() || c.is_control() || c == '\\') {
        return fallback();
    }
    let address = remote.split(['?', '#']).next().unwrap_or("");
    let (scheme, host, path) = if let Some((scheme, rest)) = address.split_once("://") {
        if !matches!(scheme, "https" | "http" | "ssh" | "git") {
            return fallback();
        }
        let Some((host, path)) = rest.split_once('/') else {
            return fallback();
        };
        (scheme, host, path)
    } else if let Some((host, path)) = address.split_once(':') {
        ("ssh", host, path)
    } else {
        return fallback();
    };
    let host = host.rsplit('@').next().unwrap_or("");
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))
        || path.is_empty()
        || !path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._~/-".contains(&b))
    {
        return fallback();
    }
    redact(&format!("{scheme}://{host}/{path}"))
}

#[derive(PartialEq, Eq)]
pub(super) struct Snapshot {
    root: PathBuf,
    git_exe: PathBuf,
    repo: String,
    commit: String,
    clean: bool,
    tree: String,
    index: String,
    inputs: Map<String>,
    external: BTreeMap<PathBuf, String>,
    fixtures: BTreeSet<PathBuf>,
}

// Length-prefix variable fields so arbitrary filesystem names cannot alias another
// sequence of records, including names with newlines and non-UTF-8 bytes.
fn frame(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
}

fn worktree(
    root: &Path,
    dir: &Path,
    fixtures: &BTreeSet<PathBuf>,
    inputs: &mut Map<String>,
    hash: &mut Sha256,
) -> Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_cached_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let fixture = fixtures.iter().any(|f| path.starts_with(f));
        if entry.file_name() == ".git" {
            if fixture {
                return Err("fixtures cannot contain Git metadata".into());
            }
            continue;
        }
        let relative = path.strip_prefix(root)?;
        frame(hash, relative.as_os_str().as_encoded_bytes());
        let meta = fs::symlink_metadata(&path)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            hash.update(meta.mode().to_be_bytes());
        }
        #[cfg(not(unix))]
        hash.update([u8::from(meta.permissions().readonly())]);
        if meta.is_dir() {
            hash.update(b"d");
            worktree(root, &path, fixtures, inputs, hash)?;
        } else if meta.is_file() {
            hash.update(b"f");
            let sha = file_digest(&path)?;
            frame(hash, sha.as_bytes());
            if fixture {
                let name = relative.to_str().ok_or("non-UTF-8 fixture file name")?;
                if inputs
                    .insert(format!("fixture/{}", redact(name)), sha)
                    .is_some()
                {
                    return Err("fixture names collide after redaction".into());
                }
            }
        } else if meta.is_symlink() && !fixture {
            hash.update(b"l");
            frame(hash, fs::read_link(&path)?.as_os_str().as_encoded_bytes());
        } else {
            return Err("unsupported file type in recorded worktree or fixture".into());
        }
    }
    Ok(())
}

fn external_digest(path: &Path, external: &mut BTreeMap<PathBuf, String>) -> Result<String> {
    let canonical = path.canonicalize()?;
    if let Some(digest) = external.get(&canonical) {
        return Ok(digest.clone());
    }
    let digest = file_digest(&canonical)?;
    external.insert(canonical, digest.clone());
    Ok(digest)
}

fn tool_inputs(
    inputs: &mut Map<String>,
    external: &mut BTreeMap<PathBuf, String>,
    role: &str,
    exe: &Path,
    args: &[String],
) -> Result<()> {
    inputs.insert(role.into(), external_digest(exe, external)?);
    let mut current = exe.to_owned();
    let mut seen = BTreeSet::from([current.canonicalize()?]);
    let mut key = role.to_owned();
    while let Some(interpreter) = transport::interpreter(&current)? {
        if !seen.insert(interpreter.canonicalize()?) {
            return Err("cyclic interpreter chain".into());
        }
        key.push_str(".interpreter");
        inputs.insert(key.clone(), external_digest(&interpreter, external)?);
        current = interpreter;
    }
    // Retain the complete ordered invocation by digest, including flags and empty
    // arguments. Never serialize a caller's fixed arguments in clear text.
    let mut invocation = Sha256::new();
    frame(&mut invocation, exe.as_os_str().as_encoded_bytes());
    for (i, arg) in args.iter().enumerate() {
        frame(&mut invocation, arg.as_bytes());
        let path = Path::new(
            arg.strip_prefix('-')
                .and_then(|s| s.split_once('='))
                .map_or(arg.as_str(), |(_, value)| value),
        );
        // A relative argument resolves in the step's fresh fixture directory.
        // Those files are already individually identified in the fixture manifest.
        if path.is_absolute() && path.is_file() {
            inputs.insert(
                format!("{role}.argument.{i}"),
                external_digest(path, external)?,
            );
        }
    }
    inputs.insert(
        format!("{role}.invocation"),
        format!("{:x}", invocation.finalize()),
    );
    Ok(())
}

pub(super) fn snapshot(catalog: &Catalog, options: &Options) -> Result<Snapshot> {
    let dir = &catalog.directory;
    let git_exe = transport::resolve_executable("git")?;
    let root =
        PathBuf::from(git(&git_exe, dir, &["rev-parse", "--show-toplevel"])?).canonicalize()?;
    let repo = match git(
        &git_exe,
        dir,
        &["config", "--local", "--get", "remote.origin.url"],
    ) {
        Ok(remote) => repository(&remote),
        Err(_) => format!(
            "local-sha256-{}",
            digest(root.as_os_str().as_encoded_bytes())
        ),
    };
    let mut inputs = Map::new();
    let mut fixtures = BTreeSet::new();
    for chain in &catalog.chains {
        if file_digest(&chain.file)? != chain.digest {
            return Err("chain file changed since catalog load".into());
        }
        if redact(&chain.id) != chain.id {
            return Err("chain identifier contains a sensitive value; record refused".into());
        }
        if !options.chains.is_empty() && !options.chains.contains(&chain.id) {
            continue;
        }
        if let Some(path) = chain.fixture_dir(dir)? {
            if !path.starts_with(&root) {
                return Err("fixture outside the recorded repository".into());
            }
            fixtures.insert(path);
        }
    }
    let mut tree = Sha256::new();
    worktree(&root, &root, &fixtures, &mut inputs, &mut tree)?;
    let mut external = BTreeMap::new();
    tool_inputs(&mut inputs, &mut external, "git", &git_exe, &[])?;
    tool_inputs(
        &mut inputs,
        &mut external,
        "concordance",
        &std::env::current_exe()?,
        &[],
    )?;
    if let Some(exe) = &options.run_exe {
        tool_inputs(&mut inputs, &mut external, "run", exe, &[])?;
    }
    for (role, name, args) in [
        ("cli", &options.cli, &options.cli_arg),
        ("mcp", &options.mcp, &options.mcp_arg),
    ] {
        if let Some(name) = name {
            tool_inputs(&mut inputs, &mut external, role, Path::new(name), args)?;
        }
    }
    Ok(Snapshot {
        repo,
        commit: git(&git_exe, dir, &["rev-parse", "HEAD"])?,
        clean: git(
            &git_exe,
            &root,
            &["status", "--porcelain", "--untracked-files=all"],
        )?
        .is_empty(),
        tree: format!("{:x}", tree.finalize()),
        index: digest(&git_bytes(
            &git_exe,
            &root,
            &["ls-files", "-v", "--stage", "-z"],
        )?),
        git_exe,
        inputs,
        external,
        fixtures,
        root,
    })
}

fn chain_scope(catalog: &Catalog, options: &Options, runs: &[Run], s: &Snapshot) -> Value {
    let mut executed: Map<Vec<&str>> = Map::new();
    for run in runs {
        executed
            .entry(run.chain.clone())
            .or_default()
            .push(&run.transport);
    }
    let omitted: Vec<_> = catalog
        .chains
        .iter()
        .filter(|c| !executed.contains_key(&c.id))
        .map(|c| &c.id)
        .collect();
    let full = options.chains.is_empty()
        && omitted.is_empty()
        && catalog.chains.iter().all(|chain| {
            let done = &executed[&chain.id];
            let actions: Vec<_> = chain
                .steps
                .iter()
                .filter_map(|s| s.action.as_ref())
                .filter_map(|id| catalog.entries[id].control.as_ref())
                .collect();
            if actions.is_empty() {
                return done.contains(&"cli");
            }
            let cli = actions.iter().all(|c| c.argv.is_some());
            let mcp = actions.iter().all(|c| c.tool.is_some());
            (cli || mcp) && (!cli || done.contains(&"cli")) && (!mcp || done.contains(&"mcp"))
        });
    let via = match options.via {
        Via::Cli => "cli",
        Via::Mcp => "mcp",
        Via::Both => "both",
    };
    json!({
        "scope": if full { "full" } else { "partial" },
        "selectors": options.chains, "via": via,
        "catalog": catalog.chains.iter().map(|c| (&c.id, &c.digest)).collect::<BTreeMap<_,_>>(),
        "executed": executed, "omitted": omitted,
        "worktree_sha256": s.tree, "index_sha256": s.index, "inputs": s.inputs
    })
}

struct Output {
    path: PathBuf,
    existing: Option<fs::Permissions>,
}

impl Output {
    fn check(path: &Path, snapshot: &Snapshot) -> Result<Self> {
        let absolute = std::path::absolute(path)?;
        let parent = absolute
            .parent()
            .ok_or("missing output parent")?
            .canonicalize()?;
        let path = parent.join(absolute.file_name().ok_or("missing output name")?);
        if path.components().any(|c| c.as_os_str() == ".git")
            || snapshot.fixtures.iter().any(|dir| path.starts_with(dir))
            || snapshot.external.contains_key(&path)
        {
            return Err(
                "record and report outputs must be outside fixtures, tools and Git metadata".into(),
            );
        }
        let existing = match fs::symlink_metadata(&path) {
            Ok(meta) => {
                if path.starts_with(&snapshot.root) || !meta.is_file() {
                    return Err("refusing to replace a worktree entry, link or special file".into());
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    if meta.nlink() > 1 {
                        return Err("refusing to replace a hard-linked output".into());
                    }
                }
                Some(meta.permissions())
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.into()),
        };
        Ok(Self { path, existing })
    }

    fn publish(self, bytes: &[u8]) -> Result<()> {
        use io::Write;
        let temp = Temp::under(self.path.parent().ok_or("missing output parent")?)?;
        let staged = temp.0.join("output");
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&staged)?;
        file.write_all(bytes)?;
        if let Some(mode) = &self.existing {
            file.set_permissions(mode.clone())?;
        }
        file.sync_all()?;
        drop(file);
        if self.existing.is_some() {
            fs::rename(staged, self.path)?;
        } else {
            // The name must still be free when the complete file becomes visible.
            fs::hard_link(staged, self.path)?;
        }
        Ok(())
    }
}

pub(super) fn write(
    dest: &Path,
    s: Snapshot,
    catalog: &Catalog,
    options: &Options,
    runs: &[Run],
    report: Option<(&Path, &[u8])>,
) -> Result<()> {
    let record = Output::check(dest, &s)?;
    let output = report
        .map(|(path, bytes)| -> Result<_> {
            let output = Output::check(path, &s)?;
            if output.path == record.path {
                return Err("--out and --record require separate destinations".into());
            }
            Ok((output, bytes))
        })
        .transpose()?;
    if snapshot(catalog, options)? != s {
        return Err("repository or chain inputs changed during the run; record refused".into());
    }
    let who = &options.who;
    let by = who.by.as_deref().ok_or("--record requires --by")?;
    let scope = chain_scope(catalog, options, runs, &s);
    let date = crate::continuous::today();
    let mut units = Vec::new();
    for r in runs {
        let absolute = r.file.canonicalize()?;
        let file = redact(
            absolute
                .strip_prefix(&s.root)?
                .to_str()
                .ok_or("invalid chain file path")?,
        );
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
                    "journey":format!("{}#{}.{}",file,r.chain,x.step),
                    "outcome":outcome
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
    let doc = json!({
        "record":"check","version":1,"id":format!("interaction-chains.{stamp}"),
        "claim": if scope["scope"] == "full" { "interaction-chains" } else { "interaction-chains.partial" },
        "repository":s.repo,"commit":s.commit,"at":date.trim(),
        "attribution":{
            "principal":redact(who.principal.as_deref().unwrap_or(by)),
            "author":{"kind":who.by_kind,"id":redact(by)},
            "harness":redact(&who.harness),"model":redact(&who.model),
            "source":{"system":"local","account":redact(&who.account)}
        },
        "environment":{
            "os":std::env::consts::OS,"arch":std::env::consts::ARCH,"runner":"local",
            "clean_worktree":s.clean,
            "tools":{
                "concordance":env!("CARGO_PKG_VERSION"),"concordance-sha256":s.inputs["concordance"],
                "git-path":redact(s.git_exe.to_str().ok_or("non-UTF-8 Git executable path")?)
            }
        },
        "chain_run":scope, "units":units
    });
    let yaml = serde_yaml::to_string(&doc)?;
    crate::project_record::parse(&yaml).map_err(|e| e.join("\n"))?;
    if let Some((output, bytes)) = output {
        output.publish(bytes)?;
    }
    record.publish(yaml.as_bytes())
}
