use super::transport::{self, command, Mcp, Observation};
use super::*;
use clap::{Args, ValueEnum};
use serde_json::json;
use std::io::{self, BufReader, Read};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, ValueEnum)]
pub enum Via {
    Cli,
    Mcp,
    Both,
}
impl Via {
    fn transports(self) -> &'static [&'static str] {
        match self {
            Self::Cli => &["cli"],
            Self::Mcp => &["mcp"],
            Self::Both => &["cli", "mcp"],
        }
    }
}
#[derive(Clone, Copy, ValueEnum)]
pub enum Format {
    Text,
    Json,
}
#[derive(Args, Clone)]
pub struct Options {
    pub catalog: PathBuf,
    /// The subject of literal run steps. The current process still judges their results.
    #[arg(long, hide = true)]
    pub(super) run_exe: Option<PathBuf>,
    #[arg(long = "chain")]
    pub chains: Vec<String>,
    #[arg(long, value_enum, default_value = "cli")]
    pub via: Via,
    #[arg(long)]
    pub(super) cli: Option<String>,
    #[arg(long, allow_hyphen_values = true)]
    pub(super) cli_arg: Vec<String>,
    #[arg(long)]
    pub(super) mcp: Option<String>,
    #[arg(long, allow_hyphen_values = true)]
    pub(super) mcp_arg: Vec<String>,
    #[arg(long, value_enum, default_value = "text")]
    format: Format,
    #[arg(long)]
    out: Option<PathBuf>,
    #[arg(long, requires = "by")]
    record: Option<PathBuf>,
    #[command(flatten)]
    pub(super) who: Attribution,
}
/// Who ran the chains, written into a `--record` check.
#[derive(Args, Clone, Default)]
pub(super) struct Attribution {
    /// The member or agent that ran the chains (the record's author id). Required with --record.
    #[arg(long)]
    pub by: Option<String>,
    /// human, agent or automation.
    #[arg(long, default_value = "agent", value_parser = ["human", "agent", "automation"])]
    pub by_kind: String,
    /// Who the work is for and accountable to (default: --by).
    #[arg(long)]
    pub principal: Option<String>,
    #[arg(long, default_value = "unknown")]
    pub model: String,
    #[arg(long, default_value = "unknown")]
    pub harness: String,
    /// Account the record is published under.
    #[arg(long, default_value = "unknown")]
    pub account: String,
}
#[derive(Serialize)]
pub(super) struct Row {
    pub step: usize,
    pub invocation: Value,
    pub passed: Option<bool>,
    pub error: Option<String>,
}
#[derive(Serialize)]
pub(super) struct Run {
    #[serde(skip)]
    pub transport_error: bool,
    #[serde(serialize_with = "report_label")]
    pub chain: String,
    pub transport: String,
    #[serde(serialize_with = "report_path")]
    pub file: PathBuf,
    pub sha256: String,
    pub steps: Vec<Row>,
}
fn report_path<S: serde::Serializer>(path: &Path, s: S) -> std::result::Result<S::Ok, S::Error> {
    s.serialize_str(&redact(&path.to_string_lossy()))
}
fn report_label<S: serde::Serializer>(label: &str, s: S) -> std::result::Result<S::Ok, S::Error> {
    s.serialize_str(&redact(label))
}
fn value_type(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn check(want: &Value, actual: Option<&Value>, label: &str) -> Result<()> {
    if actual != Some(want) {
        if matches!(label, "exit" | "ok" | "refused") {
            return Err(format!(
                "{label}: expected {want}, actual {}",
                actual.unwrap_or(&Value::Null)
            )
            .into());
        }
        return Err(format!(
            "{label} differs (expected {}, observed {})",
            value_type(want),
            actual.map(value_type).unwrap_or("missing")
        )
        .into());
    }
    Ok(())
}

fn check_paths(actual: &Value, rules: &Rules, vars: &Map<Value>) -> Result<()> {
    for (path, want) in &rules.json {
        check(
            &substitute(want, vars)?,
            path.lookup(Some(actual), vars)?,
            "JSON value",
        )?
    }
    Ok(())
}

struct StepFile {
    file: fs::File,
    deadline: Instant,
}

impl Read for StepFile {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if Instant::now() >= self.deadline {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "step timed out"));
        }
        self.file.read(buffer)
    }
}

// Open relative to anchored directory handles, including for post-run files.
// A replacement link or special file must never redirect or block an assertion.
fn anchored(
    root: &Path,
    name: &str,
    options: &mut cap_primitives::fs::OpenOptions,
) -> Result<fs::File> {
    use cap_fs_ext::{ambient_authority, FollowSymlinks, OpenOptionsFollowExt, OpenOptionsSyncExt};
    use cap_primitives::fs::{open, open_ambient_dir, open_dir_nofollow};

    let path = relative(root, name)?;
    let tail = path.strip_prefix(root)?;
    let mut dir = open_ambient_dir(root, ambient_authority())?;
    for part in tail.parent().ok_or("missing file name")?.components() {
        dir = open_dir_nofollow(&dir, Path::new(part.as_os_str()))?;
    }
    options.follow(FollowSymlinks::No).nonblock(true);
    let file = open(
        &dir,
        Path::new(tail.file_name().ok_or("missing file name")?),
        options,
    )?;
    if !file.metadata()?.is_file() {
        return Err("file expectation requires a regular file".into());
    }
    Ok(file)
}

fn regular_file(root: &Path, name: &str, deadline: Instant) -> Result<BufReader<StepFile>> {
    let file = anchored(
        root,
        name,
        cap_primitives::fs::OpenOptions::new().read(true),
    )?;
    Ok(BufReader::new(StepFile { file, deadline }))
}

/// An edit step writes or patches one regular file inside the working directory.
fn edit_file(cwd: &Path, edit: &Edit, vars: &Map<Value>, deadline: Instant) -> Result<()> {
    use std::io::Write;
    let text = |s: &str| substitute(&json!(s), vars).map(|v| plain(&v));
    let name = text(&edit.file)?;
    let content = match (&edit.content, &edit.replace, &edit.with) {
        (Some(content), None, None) => text(content)?,
        (None, Some(old), Some(new)) => {
            let (old, new) = (text(old)?, text(new)?);
            let mut data = String::new();
            regular_file(cwd, &name, deadline)?.read_to_string(&mut data)?;
            if old.is_empty() || data.matches(&old).count() != 1 {
                return Err("edit: replace must occur exactly once in the file".into());
            }
            data.replacen(&old, &new, 1)
        }
        _ => return Err("edit requires content, or replace with with".into()),
    };
    let mut options = cap_primitives::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    anchored(cwd, &name, &mut options)?.write_all(content.as_bytes())?;
    Ok(())
}

fn file_digest(root: &Path, name: &str, deadline: Instant) -> Result<Option<[u8; 32]>> {
    let path = relative(root, name)?;
    if !path.try_exists()? {
        return Ok(None);
    }
    let mut hash = Sha256::new();
    io::copy(&mut regular_file(root, name, deadline)?, &mut hash)?;
    Ok(Some(hash.finalize().into()))
}

type Checkpoints = Map<Option<[u8; 32]>>;
const UNCHANGED: &str =
    "unchanged requires an existing file with identical bytes before and after the step";
const REMAINS_ABSENT: &str = "remains_absent requires a missing path before and after the step";

fn prepare(
    template: &ExpectTemplate,
    vars: &Map<Value>,
    cwd: &Path,
    deadline: Instant,
) -> Result<(Expect, Checkpoints)> {
    let e: Expect = serde_json::from_value(template.rules.resolved_fields(vars)?)
        .map_err(|_| "invalid captured value for a step expectation")?;
    let mut checkpoints = Map::new();
    for name in &e.unchanged {
        let digest = file_digest(cwd, name, deadline)?.ok_or(UNCHANGED)?;
        checkpoints.insert(name.clone(), Some(digest));
    }
    for name in &e.remains_absent {
        if relative(cwd, name)?.try_exists()? {
            return Err(REMAINS_ABSENT.into());
        }
        checkpoints.insert(name.clone(), None);
    }
    Ok((e, checkpoints))
}

fn expectations(
    e: &Expect,
    template: &ExpectTemplate,
    a: &Observation,
    cwd: &Path,
    before: Checkpoints,
    vars: &Map<Value>,
    deadline: Instant,
) -> Result<()> {
    if let Some(n) = e.exit {
        check(&json!(n), Some(&json!(a.exit)), "exit")?
    }
    if let Some(ok) = e.ok {
        check(&json!(ok), Some(&json!(a.ok)), "ok")?
    }
    if let Some(r) = e.refused {
        check(&json!(r), Some(&json!(a.refused)), "refused")?
    }
    // Negative assertions only distinguish successful operations and declared
    // refusals. A CLI can separately assert an exact process exit status.
    if e.exit.is_none() && !a.ok && !a.refused {
        return Err("unexpected command failure".into());
    }
    if e.exit.is_none() && e.ok.is_none() && e.refused.is_none() && !a.ok {
        return Err("expected success, observed refusal".into());
    }
    if let Some(v) = &e.result {
        check(v, Some(&a.result), "result")?
    }
    if let Some(file) = &e.result_file {
        let mut data = String::new();
        regular_file(cwd, file, deadline)?.read_to_string(&mut data)?;
        if file.ends_with(".json") {
            check(
                &serde_json::from_str(&data)?,
                Some(&a.result),
                "golden JSON",
            )?
        } else {
            check(&json!(data), Some(&json!(a.stdout)), "golden text")?
        }
    }
    check_paths(&a.result, &template.rules, vars)?;
    for (name, rule, actual) in [
        ("stdout", &e.stdout, &a.stdout),
        ("stderr", &e.stderr, &a.stderr),
    ] {
        if let Some(rule) = rule {
            for (pattern, wanted) in [(&rule.contains, true), (&rule.not_contains, false)] {
                if let Some(p) = pattern {
                    if actual.contains(p) != wanted {
                        return Err(format!(
                            "{name}: substring assertion failed ({} bytes observed)",
                            actual.len()
                        )
                        .into());
                    }
                }
            }
        }
    }
    for (name, rules) in &template.files {
        let name = plain(&substitute(&json!(name), vars)?);
        let file = relative(cwd, &name)?;
        let f: File = serde_json::from_value(rules.resolved_fields(vars)?)
            .map_err(|_| "invalid captured value for a file expectation")?;
        if let Some(w) = f.exists {
            check(
                &json!(w),
                Some(&json!(file.try_exists()?)),
                "file existence",
            )?
        }
        if let Some(s) = &f.contains {
            let mut actual = String::new();
            regular_file(cwd, &name, deadline)?.read_to_string(&mut actual)?;
            if !actual.contains(s) {
                return Err(
                    format!("file substring missing ({} bytes observed)", actual.len()).into(),
                );
            }
        }
        if !rules.json.is_empty() {
            check_paths(
                &serde_json::from_reader(regular_file(cwd, &name, deadline)?)?,
                rules,
                vars,
            )?
        }
    }
    for (name, prior) in before {
        match prior {
            Some(digest) if file_digest(cwd, &name, deadline)? != Some(digest) => {
                return Err(UNCHANGED.into())
            }
            None if relative(cwd, &name)?.try_exists()? => return Err(REMAINS_ABSENT.into()),
            _ => {}
        }
    }
    Ok(())
}
fn setup(chain: &Chain, catalog: &Path, cwd: &Path) -> Result<()> {
    if let Some(fixture) = chain.fixture_dir(catalog)? {
        copy_dir(&fixture, cwd)?
    }
    if let Some(g) = &chain.given.git {
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "--", "."],
            &["commit", "-q", "--allow-empty", "-m", "Fixture"],
        ] {
            let mut git = command("git", &[], cwd, None)?;
            git.args(args);
            for role in ["AUTHOR", "COMMITTER"] {
                for (k, v) in [
                    ("NAME", "Chain"),
                    ("EMAIL", "chain@example.invalid"),
                    ("DATE", &g.date),
                ] {
                    git.env(format!("GIT_{role}_{k}"), v);
                }
            }
            let out = transport::cli(
                git,
                None,
                None,
                Instant::now() + Duration::from_secs(chain.timeout),
            )?;
            if !out.ok {
                return Err("fixture Git initialization failed".into());
            }
        }
    }
    Ok(())
}
fn run_command(
    args: &[String],
    cwd: &Path,
    clock: Option<&str>,
    exe: &Path,
    deadline: Instant,
) -> Result<Observation> {
    let sub = args[0].clone();
    let mut obs = transport::cli(
        command(
            exe.to_str().ok_or("invalid executable path")?,
            args,
            cwd,
            clock,
        )?,
        None,
        None,
        deadline,
    )?;
    // Track writes its JSON document to a file. Read the destination reported by the successful command.
    if obs.ok
        && sub == "track"
        && (args.iter().any(|a| a == "--format=json")
            || args.windows(2).any(|a| a == ["--format", "json"]))
    {
        if let Some(file) = obs.stdout.trim_end().strip_prefix("Wrote ") {
            obs.result = serde_json::from_reader(regular_file(cwd, file, deadline)?)?
        }
    }
    Ok(obs)
}
fn run_chain(catalog: &Catalog, chain: &Chain, via: &str, o: &Options) -> Result<Run> {
    let mut temp = Temp::outside_source(&catalog.directory)?;
    let cwd = &temp.0;
    setup(chain, &catalog.directory, cwd)?;
    let clock = chain.given.clock.as_deref();
    let mut vars = Map::new();
    let mut rows = Vec::new();
    let mut stopped = false;
    let mut transport_error = false;
    for (i, s) in chain.steps.iter().enumerate() {
        let invocation = json!(redact(s.action.as_deref().unwrap_or(if s.edit.is_some() {
            "edit"
        } else {
            "run"
        })));
        let deadline = Instant::now() + Duration::from_secs(s.timeout.unwrap_or(chain.timeout));
        if stopped {
            rows.push(Row {
                step: i + 1,
                invocation,
                passed: None,
                error: Some("Earlier step failed".into()),
            });
            continue;
        }
        let finish = |outcome: Result<()>, invocation_failed: bool| {
            let timed_out = Instant::now() >= deadline;
            transport_error |= invocation_failed || timed_out;
            let error = if timed_out {
                Some("invocation error: step timed out".to_owned())
            } else {
                outcome.err().map(|e| diagnostic(&e.to_string()))
            };
            stopped = error.is_some();
            rows.push(Row {
                step: i + 1,
                invocation,
                passed: Some(!stopped),
                error,
            });
        };
        let (e, before) = match prepare(&s.expect, &vars, cwd, deadline) {
            Ok(state) => state,
            Err(error) => {
                finish(Err(error), false);
                continue;
            }
        };
        if let Some(edit) = &s.edit {
            let outcome = edit_file(cwd, edit, &vars, deadline).and_then(|()| {
                let edited = Observation {
                    result: Value::Null,
                    exit: None,
                    ok: true,
                    refused: false,
                    stdout: String::new(),
                    stderr: String::new(),
                };
                expectations(&e, &s.expect, &edited, cwd, before, &vars, deadline)
            });
            finish(outcome, false);
            continue;
        }
        let observed = (|| -> Result<Observation> {
            Ok(if let Some(run) = &s.run {
                let args: Vec<String> = run
                    .iter()
                    .map(|word| substitute(&json!(word), &vars).map(|v| plain(&v)))
                    .collect::<Result<_>>()?;
                run_command(
                    &args,
                    cwd,
                    clock,
                    o.run_exe.as_deref().ok_or("missing run executable")?,
                    deadline,
                )?
            } else {
                let id = s.action.as_ref().ok_or("missing action")?;
                let control = catalog.entries[id]
                    .control
                    .as_ref()
                    .ok_or("missing control")?;
                let fields: Map<Value> =
                    serde_json::from_value(substitute(&json!(s.fields), &vars)?)?;
                let params = transport::parameters(control, &fields);
                if via == "cli" {
                    let exe = o.cli.as_deref().ok_or("do requires --cli")?;
                    let mut args = o.cli_arg.clone();
                    args.extend(transport::argv(control, &fields)?);
                    transport::cli(
                        command(exe, &args, cwd, clock)?,
                        control.stdin.as_ref().map(|_| &params),
                        control.refusal.as_ref().map(|r| r.exit.as_slice()),
                        deadline,
                    )?
                } else {
                    let name = control.tool.as_deref().ok_or("missing MCP tool")?;
                    Mcp::invoke(
                        command(
                            o.mcp.as_deref().ok_or("do requires --mcp")?,
                            &o.mcp_arg,
                            cwd,
                            clock,
                        )?,
                        name,
                        params,
                        deadline,
                        control.refusal.as_ref().and_then(|r| r.mcp.as_ref()),
                    )?
                }
            })
        })();
        let a = match observed {
            Ok(a) => a,
            Err(e) => {
                finish(Err(format!("invocation error: {e}").into()), true);
                continue;
            }
        };
        let outcome = (|| -> Result<()> {
            expectations(&e, &s.expect, &a, cwd, before, &vars, deadline)?;
            let captured = s
                .keep
                .iter()
                .map(|(name, path)| -> Result<_> {
                    let value = path.lookup(Some(&a.result), &vars)?.ok_or_else(|| {
                        format!(
                            "keep {name}: path missing from {} result",
                            value_type(&a.result)
                        )
                    })?;
                    Ok((name.clone(), value.clone()))
                })
                .collect::<Result<Map<_>>>()?;
            vars.extend(captured);
            Ok(())
        })();
        finish(outcome, false);
    }
    temp.remove()
        .map_err(|e| format!("could not remove chain working directory ({})", e.kind()))?;
    Ok(Run {
        transport_error,
        chain: chain.id.clone(),
        transport: via.into(),
        steps: rows,
        file: chain.file.clone(),
        sha256: chain.digest.clone(),
    })
}
/// `[controls]` in catalog.toml: a path is relative to the catalog's repository.
fn declared_executable(catalog: &Path, role: &str, name: &str) -> Result<String> {
    let path = Path::new(name);
    if matches!(name, "" | "." | "..") {
        return Err(format!("[controls] {role} requires an executable name").into());
    }
    if path.components().any(|c| {
        !matches!(
            c,
            std::path::Component::Normal(_) | std::path::Component::CurDir
        )
    }) {
        return Err(format!("[controls] {role} must be relative to the repository").into());
    }
    if !name.contains(std::path::is_separator) {
        return Ok(name.into());
    }
    let exe = source_root(&catalog.canonicalize()?).join(path);
    if !exe.is_file() {
        return Err(format!("[controls] {role} {name} not found; build it first").into());
    }
    Ok(exe.to_str().ok_or("non-UTF8 executable path")?.to_owned())
}
fn prepare_run<'a>(catalog: &'a Catalog, o: &mut Options) -> Result<Vec<&'a Chain>> {
    for id in &o.chains {
        if !catalog.chains.iter().any(|c| &c.id == id) {
            return Err(format!("unknown chain {id}").into());
        }
    }
    let chains: Vec<_> = catalog
        .chains
        .iter()
        .filter(|c| o.chains.is_empty() || o.chains.contains(&c.id))
        .collect();
    if chains.is_empty() {
        return Err("no chains to run".into());
    }
    let mut steps = chains.iter().flat_map(|c| &c.steps);
    let has_controls = steps.clone().any(|s| s.action.is_some());
    o.run_exe = if steps.any(|s| s.run.is_some()) {
        Some(match &o.run_exe {
            Some(path) => path.canonicalize()?,
            None => std::env::current_exe()?,
        })
    } else {
        None
    };
    let declared = &catalog.config.controls;
    for (role, exe, args, from, from_args) in [
        (
            "cli",
            &mut o.cli,
            &mut o.cli_arg,
            &declared.cli,
            &declared.cli_args,
        ),
        (
            "mcp",
            &mut o.mcp,
            &mut o.mcp_arg,
            &declared.mcp,
            &declared.mcp_args,
        ),
    ] {
        if !has_controls || !o.via.transports().contains(&role) {
            *exe = None;
            continue;
        }
        // A flag replaces the catalog's executable and its arguments.
        if let (None, Some(name)) = (&exe, from) {
            *exe = Some(declared_executable(&catalog.directory, role, name)?);
            if args.is_empty() {
                args.clone_from(from_args);
            }
        }
        let name = exe.as_mut().ok_or_else(|| {
            format!("missing --{role} executable (or [controls] {role} in catalog.toml)")
        })?;
        *name = transport::resolve_executable(name)?
            .to_str()
            .ok_or("non-UTF8 executable path")?
            .to_owned();
    }
    Ok(chains)
}

pub fn run(mut o: Options) -> Result<bool> {
    transport::check_depth()?;
    let mut catalog = Catalog::load(&o.catalog)?;
    let snapshot = if o.record.is_some() {
        // Snapshot the same selection and tool inputs that execution will resolve
        // from the catalog reloaded inside the recording window.
        let mut initial = o.clone();
        prepare_run(&catalog, &mut initial)?;
        let before = super::record::snapshot(&catalog, &initial)?;
        catalog = Catalog::load(&o.catalog)?;
        Some(before)
    } else {
        None
    };
    let mut runs = Vec::new();
    for c in prepare_run(&catalog, &mut o)? {
        let transports: &[&str] = if c.steps.iter().all(|s| s.action.is_none()) {
            &["cli"]
        } else {
            o.via.transports()
        };
        for via in transports {
            runs.push(
                run_chain(&catalog, c, via, &o).map_err(|e| format!("{} [{via}]: {e}", c.id))?,
            );
        }
    }
    let mut text = String::new();
    match o.format {
        Format::Json => text = format!("{}\n", serde_json::to_string_pretty(&runs)?),
        Format::Text => {
            for r in &runs {
                for s in &r.steps {
                    text.push_str(&format!(
                        "{} [{}] step {} {} {}{}\n",
                        redact(&r.chain),
                        r.transport,
                        s.step,
                        match s.passed {
                            Some(true) => "pass",
                            Some(false) => "FAIL",
                            None => "not-run",
                        },
                        s.invocation,
                        s.error
                            .as_ref()
                            .map(|e| format!(": {e}"))
                            .unwrap_or_default()
                    ))
                }
            }
        }
    }
    if let (Some(dest), Some(snap)) = (&o.record, snapshot) {
        super::record::write(
            dest,
            snap,
            &catalog,
            &o,
            &runs,
            o.out.as_deref().map(|p| (p, text.as_bytes())),
        )?
    }
    if let Some(dest) = &o.out {
        if o.record.is_none() {
            fs::write(dest, text)?
        }
    } else {
        print!("{text}")
    }
    if let Some(r) = runs.iter().find(|r| r.transport_error) {
        return Err(format!(
            "{} [{}]: invocation error; see the report",
            r.chain, r.transport
        )
        .into());
    }
    Ok(runs
        .iter()
        .all(|r| r.steps.iter().all(|s| s.passed == Some(true))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::FromArgMatches;

    #[test]
    fn declared_executable_distinguishes_names_from_paths() -> Result<()> {
        let catalog = Path::new("tests/chains");
        assert_eq!(declared_executable(catalog, "cli", ".probe")?, ".probe");
        for invalid in ["", ".", "..", "missing-probe/"] {
            assert!(
                declared_executable(catalog, "cli", invalid).is_err(),
                "{invalid:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn expired_edit_reports_invocation_timeout() -> Result<()> {
        let args = Options::augment_args(clap::Command::new("run"))
            .get_matches_from(["run", "tests/chains/fixtures/runner/edit"]);
        let options = Options::from_arg_matches(&args)?;
        let mut catalog = Catalog::load(&options.catalog)?;
        let mut chain = catalog
            .chains
            .pop()
            .expect("fixture contains an edit chain");
        // Expire the loaded step immediately without depending on filesystem speed.
        chain.steps[0].timeout = Some(0);
        let report = run_chain(&catalog, &chain, "cli", &options)?;
        assert!(report.transport_error);
        assert_eq!(report.steps[0].passed, Some(false));
        assert_eq!(
            report.steps[0].error.as_deref(),
            Some("invocation error: step timed out")
        );
        Ok(())
    }
}
