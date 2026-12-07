use super::transport::{self, command, Mcp, Observation};
use super::*;
use clap::{Args, ValueEnum};
use serde_json::json;

#[derive(Clone, Copy, ValueEnum)]
pub enum Via {
    Cli,
    Mcp,
    Both,
}
#[derive(Clone, Copy, ValueEnum)]
pub enum Format {
    Text,
    Json,
}
#[derive(Args)]
pub struct Options {
    pub catalog: PathBuf,
    #[arg(long = "chain")]
    pub chains: Vec<String>,
    #[arg(long, value_enum, default_value = "cli")]
    pub via: Via,
    #[arg(long)]
    cli: Option<String>,
    #[arg(long, allow_hyphen_values = true)]
    cli_arg: Vec<String>,
    #[arg(long)]
    mcp: Option<String>,
    #[arg(long, allow_hyphen_values = true)]
    mcp_arg: Vec<String>,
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
#[derive(Args, Default)]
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
    pub chain: String,
    pub transport: String,
    pub file: PathBuf,
    pub sha256: String,
    pub steps: Vec<Row>,
}
fn check(want: &Value, actual: Option<&Value>, label: &str) -> Result<()> {
    if actual != Some(want) {
        return Err(format!(
            "{label}: expected {want}, actual {}",
            actual
                .map(Value::to_string)
                .unwrap_or_else(|| "<missing>".into())
        )
        .into());
    }
    Ok(())
}
fn json_checks(actual: &Value, checks: &Map<Value>) -> Result<()> {
    for (p, want) in checks {
        check(want, path(Some(actual), p)?, p)?
    }
    Ok(())
}
fn bytes(root: &Path, name: &str) -> Result<Option<Vec<u8>>> {
    match fs::read(relative(root, name)?) {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn expectations(
    e: &Expect,
    a: &Observation,
    cwd: &Path,
    before: Map<Option<Vec<u8>>>,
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
    if e.exit.is_none() && e.ok.is_none() && e.refused.is_none() && !a.ok {
        return Err(format!("expected success, actual {}", json!(a)).into());
    }
    if let Some(v) = &e.result {
        check(v, Some(&a.result), "result")?
    }
    if let Some(file) = &e.result_file {
        let data = fs::read_to_string(relative(cwd, file)?)?;
        if file.ends_with(".json") {
            check(&serde_json::from_str(&data)?, Some(&a.result), file)?
        } else {
            check(&json!(data), Some(&json!(a.stdout)), file)?
        }
    }
    json_checks(&a.result, &e.json)?;
    for (name, rule, actual) in [
        ("stdout", &e.stdout, &a.stdout),
        ("stderr", &e.stderr, &a.stderr),
    ] {
        if let Some(rule) = rule {
            for (pattern, wanted) in [(&rule.contains, true), (&rule.not_contains, false)] {
                if let Some(p) = pattern {
                    if actual.contains(p) != wanted {
                        return Err(format!(
                            "{name}: expected contains({p:?}) = {wanted}, actual {actual:?}"
                        )
                        .into());
                    }
                }
            }
        }
    }
    for (name, f) in &e.files {
        let file = relative(cwd, name)?;
        if let Some(w) = f.exists {
            check(&json!(w), Some(&json!(file.try_exists()?)), name)?
        }
        if let Some(s) = &f.contains {
            let actual = fs::read_to_string(&file)?;
            if !actual.contains(s) {
                return Err(format!("{name}: expected to contain {s:?}, actual {actual:?}").into());
            }
        }
        if !f.json.is_empty() {
            json_checks(&serde_json::from_slice(&fs::read(file)?)?, &f.json)?
        }
    }
    for (name, old) in before {
        if old != bytes(cwd, &name)? {
            return Err(
                format!("{name}: expected unchanged bytes, actual contents changed").into(),
            );
        }
    }
    Ok(())
}
fn setup(chain: &Chain, cwd: &Path) -> Result<()> {
    if let Some(f) = &chain.given.fixture {
        copy_dir(
            &chain
                .file
                .parent()
                .ok_or("missing chain directory")?
                .join(f),
            cwd,
        )?
    }
    if let Some(g) = &chain.given.git {
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "--", "."],
            &["commit", "-q", "--allow-empty", "-m", "Fixture"],
        ] {
            let mut git = command("git", &[], cwd, None);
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
            let out = git.output()?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).into_owned().into());
            }
        }
    }
    Ok(())
}
fn run_command(args: &mut Vec<String>, cwd: &Path, clock: Option<&str>) -> Result<Observation> {
    let sub = args[0].clone();
    if let Some(today) = clock {
        if matches!(sub.as_str(), "track" | "suite" | "gate-release")
            && !args
                .iter()
                .any(|a| a == "--today" || a.starts_with("--today="))
        {
            args.extend(["--today".into(), today.into()])
        }
    }
    let exe = std::env::current_exe()?;
    let mut obs = transport::cli(
        command(
            exe.to_str().ok_or("invalid executable path")?,
            args,
            cwd,
            clock,
        ),
        None,
        None,
    )?;
    // Track writes its JSON document to a file. Read the destination reported by the successful command.
    if obs.ok
        && sub == "track"
        && (args.iter().any(|a| a == "--format=json")
            || args.windows(2).any(|a| a == ["--format", "json"]))
    {
        if let Some(file) = obs.stdout.trim_end().strip_prefix("Wrote ") {
            obs.result = serde_json::from_slice(&fs::read(relative(cwd, file)?)?)?
        }
    }
    Ok(obs)
}
fn run_chain(catalog: &Catalog, chain: &Chain, via: &str, o: &Options) -> Result<Run> {
    let temp = Temp::new()?;
    let cwd = &temp.0;
    setup(chain, cwd)?;
    let clock = chain.given.clock.as_deref();
    let mut vars = Map::new();
    let mut mcp = None;
    let mut rows = Vec::new();
    let mut stopped = false;
    let mut transport_error = false;
    for (i, s) in chain.steps.iter().enumerate() {
        let mut invocation = s
            .action
            .as_deref()
            .map(Value::from)
            .unwrap_or_else(|| json!(s.run));
        if stopped {
            rows.push(Row {
                step: i + 1,
                invocation,
                passed: None,
                error: Some("Earlier step failed".into()),
            });
            continue;
        }
        let names: Vec<String> = s
            .expect
            .get("unchanged")
            .map(|names| -> Result<_> { Ok(serde_json::from_value(substitute(names, &vars)?)?) })
            .transpose()?
            .unwrap_or_default();
        let before = names
            .into_iter()
            .map(|n| {
                let b = bytes(cwd, &n)?;
                Ok((n, b))
            })
            .collect::<Result<_>>()?;
        let observed = (|| -> Result<Observation> {
            Ok(if let Some(run) = &s.run {
                let mut args: Vec<String> = run
                    .iter()
                    .map(|word| substitute(&json!(word), &vars).map(|v| plain(&v)))
                    .collect::<Result<_>>()?;
                invocation = json!(args);
                run_command(&mut args, cwd, clock)?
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
                    invocation = json!({"exe":exe,"argv":args,"stdin":control.stdin.as_ref().map(|_|&params)});
                    transport::cli(
                        command(exe, &args, cwd, clock),
                        control.stdin.as_ref().map(|_| &params),
                        control.refusal.as_ref().map(|r| r.exit.as_slice()),
                    )?
                } else {
                    let name = control.tool.as_deref().ok_or("missing MCP tool")?;
                    invocation = json!({"tool":name,"arguments":params});
                    if mcp.is_none() {
                        mcp = Some(Mcp::open(command(
                            o.mcp.as_deref().ok_or("do requires --mcp")?,
                            &o.mcp_arg,
                            cwd,
                            clock,
                        ))?)
                    }
                    mcp.as_mut()
                        .ok_or("missing MCP session")?
                        .call(name, params)?
                }
            })
        })();
        let a = match observed {
            Ok(a) => a,
            Err(e) => {
                rows.push(Row {
                    step: i + 1,
                    invocation,
                    passed: Some(false),
                    error: Some(format!("invocation error: {e}")),
                });
                transport_error = true;
                stopped = true;
                continue;
            }
        };
        let outcome = (|| -> Result<()> {
            let captured = s
                .keep
                .iter()
                .map(|(name, p)| -> Result<_> {
                    let p = plain(&substitute(&json!(p), &vars)?);
                    Ok((
                        name.clone(),
                        path(Some(&a.result), &p)?
                            .ok_or_else(|| {
                                format!("keep {name}: expected {p}, actual {}", a.result)
                            })?
                            .clone(),
                    ))
                })
                .collect::<Result<Map<_>>>()?;
            vars.extend(captured);
            let e: Expect = serde_json::from_value(substitute(&s.expect, &vars)?)?;
            expectations(&e, &a, cwd, before)
        })();
        let passed = outcome.is_ok();
        rows.push(Row {
            step: i + 1,
            invocation,
            passed: Some(passed),
            error: outcome.err().map(|e| e.to_string()),
        });
        stopped = !passed;
    }
    Ok(Run {
        transport_error,
        chain: chain.id.clone(),
        transport: via.into(),
        steps: rows,
        file: chain.file.clone(),
        sha256: chain.digest.clone(),
    })
}
pub fn run(mut o: Options) -> Result<bool> {
    for name in [&mut o.cli, &mut o.mcp].into_iter().flatten() {
        if Path::new(name).components().count() > 1 {
            *name = std::path::absolute(&*name)?
                .to_str()
                .ok_or("non-UTF8 executable path")?
                .to_owned();
        }
    }
    let catalog = Catalog::load(&o.catalog)?;
    let chains = &catalog.chains;
    for id in &o.chains {
        if !chains.iter().any(|c| &c.id == id) {
            return Err(format!("unknown chain {id}").into());
        }
    }
    let snapshot = o
        .record
        .as_ref()
        .map(|_| super::record::snapshot(&o.catalog))
        .transpose()?;
    let mut runs = Vec::new();
    for c in chains
        .iter()
        .filter(|c| o.chains.is_empty() || o.chains.contains(&c.id))
    {
        let transports: &[&str] = if c.steps.iter().all(|s| s.action.is_none()) {
            &["cli"]
        } else {
            match o.via {
                Via::Cli => &["cli"],
                Via::Mcp => &["mcp"],
                Via::Both => &["cli", "mcp"],
            }
        };
        for via in transports {
            if c.steps.iter().any(|s| s.action.is_some())
                && ((*via == "cli" && o.cli.is_none()) || (*via == "mcp" && o.mcp.is_none()))
            {
                return Err(format!("missing --{via} executable").into());
            }
            runs.push(
                run_chain(&catalog, c, via, &o).map_err(|e| format!("{} [{via}]: {e}", c.id))?,
            );
        }
    }
    if runs.is_empty() {
        return Err("no chains to run".into());
    }
    let mut text = String::new();
    match o.format {
        Format::Json => text = format!("{}\n", serde_json::to_string_pretty(&runs)?),
        Format::Text => {
            for r in &runs {
                for s in &r.steps {
                    text.push_str(&format!(
                        "{} [{}] step {} {} {}{}\n",
                        r.chain,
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
        super::record::write(dest, snap, &runs, &o.who)?
    }
    if let Some(dest) = &o.out {
        fs::write(dest, text)?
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
