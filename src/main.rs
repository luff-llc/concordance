use clap::{Parser, Subcommand, ValueEnum};
use concordance::{
    ui::{Tokens, UiCatalog},
    Catalog, Language, Result, RootOptions, Suite, TrackFormat,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    version,
    about = "Native product contracts: behavior, design tokens, screens, capture plans, and parity"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}
#[derive(Subcommand)]
enum ChainCommand {
    List {
        catalog: PathBuf,
    },
    Run(Box<concordance::chains::runner::Options>),
    Mutate {
        catalog: PathBuf,
        #[arg(long)]
        chain: String,
        #[arg(long)]
        replace: String,
        /// Trusted Concordance executable that evaluates the baseline and the mutant.
        #[arg(long)]
        judge: Option<PathBuf>,
        /// Options passed to each `chain run`, after `--` (for example `-- --cli ./tool.py`).
        /// Relative paths resolve against the repository root of the copy, so a mutated
        /// tool script is the one that runs.
        #[arg(last = true)]
        run_args: Vec<String>,
    },
}
#[derive(Subcommand)]
enum Command {
    /// List, run or mutation-check interaction chains.
    Chain {
        #[command(subcommand)]
        command: ChainCommand,
    },
    /// Validate schema, IDs, dependency DAG, retirement records and evidence files.
    Validate {
        dir: PathBuf,
        #[command(flatten)]
        roots: Roots,
        #[arg(long)]
        repo: Option<PathBuf>,
        /// Fail on warnings (resolved blockers, implemented records with open work).
        #[arg(long)]
        strict: bool,
    },
    /// Preview behavior coverage, verification and delivery evidence across catalogs and targets.
    Rollout {
        /// Catalog directories. Use distinct directory names to identify apps in evidence.
        #[arg(required = true, num_args = 1..)]
        catalogs: Vec<PathBuf>,
        /// Target platform id. Repeat or supply a comma-separated list.
        #[arg(long = "platform", required = true, value_delimiter = ',')]
        platforms: Vec<String>,
        /// Optional rollout evidence TOML with delivery receipts and scoped prerequisites.
        #[arg(long)]
        evidence: Option<PathBuf>,
        /// Print a machine-readable report.
        #[arg(long)]
        json: bool,
    },
    /// Preview a batch of platform record edits as one validated Git patch.
    Propose {
        dir: PathBuf,
        /// TOML file containing ordered [[edit]] records.
        proposal: PathBuf,
        #[command(flatten)]
        roots: Roots,
        #[arg(long)]
        repo: Option<PathBuf>,
        /// Permit rewriting non-canonical area formatting, including YAML comments.
        #[arg(long)]
        allow_reformat: bool,
        /// Treat final catalog warnings as errors.
        #[arg(long)]
        strict: bool,
    },
    /// Print the colophon/area/1 document of the entries with an `agent` field.
    Area {
        dir: PathBuf,
        /// Prefix of every tool name (`section__action`).
        #[arg(long)]
        section: String,
        /// Section of the library it works in, such as reading.saved.
        #[arg(long)]
        library: Option<String>,
        /// The area's name, shown to people.
        #[arg(long)]
        name: String,
        /// Take only the entries on this surface.
        #[arg(long)]
        surface: Option<String>,
    },
    /// Export interactive controls as JSON or serve their local browser UI.
    Controls {
        dir: PathBuf,
        /// Serve controls on an ephemeral loopback port (requires Python 3.9+).
        #[arg(long)]
        serve: bool,
        /// Executable to receive declared CLI argument vectors.
        #[arg(long, requires = "serve")]
        cli: Option<String>,
        /// Host-selected argument placed before the control's arguments (repeatable).
        #[arg(long, requires = "cli", allow_hyphen_values = true)]
        cli_arg: Vec<String>,
        /// Executable for a local stdio MCP server (requires the Python mcp v1 SDK).
        #[arg(long, requires = "serve")]
        mcp: Option<String>,
        /// Fixed startup argument for the MCP server (repeatable).
        #[arg(long, requires = "mcp", allow_hyphen_values = true)]
        mcp_arg: Vec<String>,
        /// Forward a named environment variable to the MCP server (repeatable).
        #[arg(long, requires = "mcp", value_name = "NAME")]
        mcp_env: Vec<String>,
    },
    /// Generate the configured baseline-to-target parity report.
    Report {
        dir: PathBuf,
        #[command(flatten)]
        roots: Roots,
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        check: bool,
    },
    /// Releases, open bugs and requests, unverified fixes, gaps and shared features
    /// (tracker/releases.yaml and tracker/issues.yaml beside catalog.toml; see docs/tracker.md).
    Track {
        dir: PathBuf,
        /// Default: DIR/tracker.md (DIR/tracker.json with --format json).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Compare with the existing file and fail when it differs; never writes.
        #[arg(long)]
        check: bool,
        #[arg(long, value_enum, default_value = "markdown")]
        format: TrackFormatArg,
        /// YYYY-MM-DD; marks overdue releases and lists upcoming windows.
        #[arg(long)]
        today: Option<String>,
    },
    /// Append facts to tracker/log.jsonl (reported, fixed, verified, reopened, uploaded,
    /// released, pulled) or scan git for them; see docs/tracker.md ("Log").
    Log(concordance::log::LogArgs),
    /// Join several app catalogs (suite.toml) into one view of releases, beats and shared features.
    Suite {
        suite: PathBuf,
        /// Default: suite.md (suite.json with --format json) beside the suite file.
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        check: bool,
        #[arg(long, value_enum, default_value = "markdown")]
        format: TrackFormatArg,
        /// YYYY-MM-DD; hides beats before this date.
        #[arg(long)]
        today: Option<String>,
    },
    /// Generate design tokens (swift, kotlin or css), preserving every existing file.
    Tokens {
        dir: PathBuf,
        #[arg(long, value_enum)]
        platform: TokenPlatform,
        #[arg(long)]
        out: PathBuf,
    },
    /// Print required screen/state pairs and create skipped tests for missing captures.
    CapturePlan {
        dir: PathBuf,
        #[arg(long)]
        platform: String,
        /// Native test language (defaults to Swift for ios, Kotlin for android).
        #[arg(long, value_enum)]
        language: Option<Native>,
        #[arg(long)]
        captures: Option<PathBuf>,
        #[arg(long)]
        out: Option<PathBuf>,
        /// Print per-area and per-screen capture coverage (Markdown) instead of the plan,
        /// without writing stubs. --platform may list several platforms, comma-separated.
        #[arg(long)]
        coverage: bool,
    },
    /// Compare native captures and write an HTML report; similarity never gates parity.
    Compare {
        dir: PathBuf,
        #[arg(long)]
        captures: PathBuf,
        #[arg(long)]
        baseline: Option<String>,
        #[arg(long)]
        target: Option<String>,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        check: bool,
    },
    /// Fold reviewer notes (review.json from compare) into proposed verification records.
    /// Writes a patch for a person to apply; never edits the catalog.
    Verify {
        dir: PathBuf,
        #[arg(long)]
        review: PathBuf,
        /// Capture directory used to refuse skipped or missing captures (default DIR/captures).
        #[arg(long)]
        captures: Option<PathBuf>,
        /// Patch output path (default: stdout).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Set or clear a platform record's status and bookkeeping in place (never verification).
    Set {
        dir: PathBuf,
        /// `entry.id`, `entry.id#detail` or `entry.id/detail`.
        target: String,
        #[arg(long)]
        platform: String,
        #[arg(long, value_enum)]
        status: Option<StatusArg>,
        #[arg(long, alias = "by")]
        implemented_by: Option<String>,
        #[arg(long)]
        gap: Option<String>,
        #[arg(long)]
        notes: Option<String>,
        /// Comma-separated blocker keys.
        #[arg(long, value_delimiter = ',')]
        blocked_by: Option<Vec<String>>,
        /// Field to remove: gap, notes, implemented_by, blocked_by, verification, source, tests.
        #[arg(long)]
        clear: Vec<String>,
        /// Record an intended difference from the baseline; a stale record returns to its
        /// previous status.
        #[arg(long)]
        intended: Option<String>,
        /// Task directory from `sync --tasks-dir`; closing a stale record appends a note there.
        #[arg(long)]
        tasks_dir: Option<PathBuf>,
        /// Commit that closed a stale record (default: HEAD of the platform root).
        #[arg(long)]
        closing_commit: Option<String>,
        /// Mark the record stale against the current baseline pin (triage of a review task).
        #[arg(long)]
        stale: bool,
        /// Record that the record needs no change at the current baseline pin.
        #[arg(long)]
        reviewed_unchanged: bool,
        /// Set a field to null on an inheriting platform, unsetting the parent's value.
        #[arg(long)]
        unset: Vec<String>,
        /// Allow rewriting a file whose layout is not canonical (comments are lost).
        #[arg(long)]
        allow_reformat: bool,
    },
    /// Anchor helpers.
    Anchors {
        #[command(subcommand)]
        action: AnchorsAction,
    },
    /// Re-locate line and symbol anchors from the baseline pin to a new commit.
    RebaseAnchors {
        dir: PathBuf,
        #[command(flatten)]
        roots: Roots,
        #[arg(long)]
        to: String,
        /// Starting commit (default: the platform's baseline pin).
        #[arg(long)]
        from: Option<String>,
        /// Platform (default: the report baseline).
        #[arg(long)]
        platform: Option<String>,
        /// Rewrite moved references in the area files.
        #[arg(long)]
        write: bool,
        #[arg(long)]
        allow_reformat: bool,
        #[arg(long, value_enum, default_value = "markdown")]
        format: DriftFormat,
    },
    /// CI gate: user-visible changes need a covering catalog change. Exit 0 pass, 1 fail, 2 error.
    Gate {
        dir: PathBuf,
        #[command(flatten)]
        roots: Roots,
        #[arg(long)]
        platform: String,
        #[arg(long, requires = "head", conflicts_with = "patch")]
        base: Option<String>,
        #[arg(long, requires = "base")]
        head: Option<String>,
        /// A unified diff (for example from an integration script) instead of a range.
        #[arg(long)]
        patch: Option<PathBuf>,
        /// Commit message for --patch, searched for a `Catalog: none — <reason>` trailer.
        #[arg(long, requires = "patch")]
        message_file: Option<PathBuf>,
        /// Repository checkout containing the platform root.
        #[arg(long)]
        repo: Option<PathBuf>,
        /// Also write the Markdown summary here (for example $GITHUB_STEP_SUMMARY).
        #[arg(long)]
        summary: Option<PathBuf>,
        /// Override `[gate.<platform>] files`: enforce, report or off.
        #[arg(long, value_parser = parse_gate_mode)]
        files: Option<concordance::GateMode>,
        /// Override `[gate.<platform>] surfaces`: enforce, report or off.
        #[arg(long, value_parser = parse_gate_mode)]
        surfaces: Option<concordance::GateMode>,
    },
    /// List every `Catalog: none` trailer in a commit range, with recurring reasons.
    Waivers {
        dir: PathBuf,
        #[command(flatten)]
        roots: Roots,
        /// Read commits from this platform's root (default: the catalog's repository).
        #[arg(long)]
        platform: Option<String>,
        #[arg(long)]
        base: String,
        #[arg(long, default_value = "HEAD")]
        head: String,
        #[arg(long)]
        repo: Option<PathBuf>,
        #[arg(long, value_enum, default_value = "markdown")]
        format: ScanFormat,
    },
    /// Mark target records stale where the source baseline changed; tasks, issues, new pin.
    Sync {
        dir: PathBuf,
        #[command(flatten)]
        roots: Roots,
        #[arg(long)]
        platform_from: String,
        #[arg(long)]
        platform_to: String,
        #[arg(long, default_value = "HEAD")]
        to: String,
        #[arg(long)]
        tasks_dir: Option<PathBuf>,
        /// Capture directory whose files are listed in tasks.
        #[arg(long)]
        captures: Option<PathBuf>,
        /// Open or update issues: only `gh` is supported.
        #[arg(long)]
        issues: Option<String>,
        #[arg(long, default_value = "parity")]
        label: String,
        /// Write records, tasks, issues and the new pin (default: dry run).
        #[arg(long)]
        apply: bool,
        /// What file-level (coarse) hits do: queue a review task (default) or mark stale.
        #[arg(long, value_enum, default_value = "review")]
        coarse_as: CoarseAs,
    },
    /// Every platform ships the `[version] source` version. Exit 0 pass, 1 mismatch, 2 error.
    VersionCheck {
        dir: PathBuf,
        #[command(flatten)]
        roots: Roots,
        #[arg(long)]
        platform: Option<String>,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// Release check: stale records older than their limit fail. Exit 0 pass, 1 fail, 2 error.
    GateRelease {
        dir: PathBuf,
        #[command(flatten)]
        roots: Roots,
        /// Skip the version check that runs when catalog.toml has a [version] section.
        #[arg(long)]
        skip_version: bool,
        #[arg(long)]
        repo: Option<PathBuf>,
        #[arg(long)]
        platform: String,
        #[arg(long)]
        max_age_days: u32,
        /// Per detail kind, KIND=DAYS (repeatable), for example copy=0.
        #[arg(long = "max-age-days-for", value_parser = parse_kind_limit)]
        max_age_days_for: Vec<(concordance::DetailKind, u32)>,
        /// Date to measure age from (default: today, UTC).
        #[arg(long)]
        today: Option<String>,
    },
    /// System surfaces: what each app declares (widgets, controls, watch, car...).
    Surfaces {
        #[command(subcommand)]
        action: SurfacesAction,
    },
    /// String resources from an Apple string catalog.
    Strings {
        #[command(subcommand)]
        action: StringsAction,
    },
    /// Edit reviewer notes (review.json) without the browser.
    Review {
        #[command(subcommand)]
        action: ReviewAction,
    },
    /// Generate parity.md with a fresh screen summary for every platform.
    UiReport {
        dir: PathBuf,
        #[command(flatten)]
        roots: Roots,
        #[arg(long)]
        captures: Option<PathBuf>,
        #[arg(long)]
        baseline: Option<String>,
        #[arg(long)]
        out: Option<PathBuf>,
        /// Reviewer notes from compare; appends the capture tooling-debt list.
        #[arg(long)]
        review: Option<PathBuf>,
        /// Check report freshness without writing (same semantics as report --check).
        #[arg(long)]
        check: bool,
    },
    /// Print an entry or a native implementation brief.
    Entry {
        dir: PathBuf,
        #[command(flatten)]
        roots: Roots,
        id: String,
        #[arg(long, value_enum, default_value = "json")]
        format: Format,
        /// Include detail items (numbers, baseline evidence, per-platform status) in briefs.
        #[arg(long)]
        details: bool,
    },
    /// Pull missing/partial work, prerequisites first, then highest impact.
    Next {
        dir: PathBuf,
        #[command(flatten)]
        roots: Roots,
        #[arg(long)]
        platform: String,
        #[arg(long)]
        area: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
        /// Also select implemented entries with open details and print one row per open detail.
        #[arg(long)]
        details: bool,
        /// Include work held back by open blockers (marked in the title column).
        #[arg(long)]
        include_blocked: bool,
        /// Only surface gaps on this `[surfaces]` ID.
        #[arg(long, conflicts_with = "no_surfaces")]
        surface: Option<String>,
        /// Leave surface gaps out (the queue before surfaces existed).
        #[arg(long)]
        no_surfaces: bool,
    },
    /// List entries with changed baseline evidence and uncatalogued source changes.
    Drift {
        dir: PathBuf,
        #[command(flatten)]
        roots: Roots,
        #[arg(long)]
        platform: Option<String>,
        #[arg(long)]
        since: Option<String>,
        #[arg(long, default_value = "HEAD")]
        to: String,
        #[arg(long, value_enum, default_value = "markdown")]
        format: DriftFormat,
    },
    /// Generate native accessibility-identifier constants.
    Ids {
        dir: PathBuf,
        #[arg(long, value_enum)]
        platform: Native,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        package: Option<String>,
    },
    /// Create TODO acceptance test skeletons, preserving all existing files.
    Journeys {
        dir: PathBuf,
        #[arg(long, value_enum)]
        platform: Native,
        #[arg(long)]
        out: PathBuf,
    },
    /// Scan a repository and write a starting catalog directory; never overwrites.
    Init {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Default: the repository directory's name.
        #[arg(long)]
        app: Option<String>,
        /// Catalog directory, relative to --repo (default spec/<app>).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Only search this subtree (relative to --repo) for markers and sources; repeatable.
        /// Marker files in its parent directories still count.
        #[arg(long = "scope")]
        scopes: Vec<PathBuf>,
        /// Print the plan and catalog.toml without writing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Source files by candidate area, strings, identifiers and tests, and which entries cite them.
    Inventory {
        dir: PathBuf,
        #[command(flatten)]
        roots: Roots,
        #[arg(long)]
        repo: Option<PathBuf>,
        #[arg(long)]
        platform: Option<String>,
        /// List only items no entry cites.
        #[arg(long)]
        uncatalogued: bool,
        #[arg(long, value_enum, default_value = "markdown")]
        format: DriftFormat,
    },
    /// Write one audit brief per candidate area (a parity brief with --target); never overwrites.
    PlanAudit {
        dir: PathBuf,
        #[command(flatten)]
        roots: Roots,
        #[arg(long)]
        repo: Option<PathBuf>,
        /// Default: the report baseline.
        #[arg(long)]
        platform: Option<String>,
        #[arg(long)]
        target: Option<String>,
        /// Default: DIR/tasks.
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        area: Option<String>,
    },
    /// Print the agent kit for this catalog.
    Guide { dir: PathBuf },
}
#[derive(Subcommand)]
enum AnchorsAction {
    /// Propose `#Symbol` anchors for an entry's file-level evidence.
    Suggest {
        dir: PathBuf,
        id: String,
        #[command(flatten)]
        roots: Roots,
        #[arg(long)]
        platform: Option<String>,
    },
}
#[derive(Subcommand)]
enum SurfacesAction {
    /// List declared surfaces and compare them with the catalog. Exit 0 pass, 1 findings, 2 error.
    Scan {
        dir: PathBuf,
        #[command(flatten)]
        roots: Roots,
        /// Platforms to scan (repeatable; default: every `[surface_scan]` platform).
        #[arg(long)]
        platform: Vec<String>,
        /// Read files from this Git revision of each platform root instead of the working tree.
        #[arg(long)]
        revision: Option<String>,
        #[arg(long)]
        repo: Option<PathBuf>,
        #[arg(long, value_enum, default_value = "markdown")]
        format: ScanFormat,
        /// Also fail on status disagreements and coarse matches.
        #[arg(long)]
        strict: bool,
    },
}
#[derive(Clone, Copy, ValueEnum)]
enum ScanFormat {
    Markdown,
    Json,
}
#[derive(Subcommand)]
enum StringsAction {
    /// Write Android `strings_<app>_shared.xml` files for keys used by copy details.
    Export {
        dir: PathBuf,
        /// The `.xcstrings` file.
        #[arg(long)]
        from: PathBuf,
        /// Export keys referenced by copy details (`copy.key`); required.
        #[arg(long)]
        keys_from_catalog: bool,
        /// Also look up copy details without a key by their text (English-text keys).
        #[arg(long)]
        match_text: bool,
        #[arg(long, default_value = "android")]
        platform: String,
        /// App name used in file and resource names (default: the catalog directory name).
        #[arg(long)]
        app: Option<String>,
        /// Android `res` directory.
        #[arg(long)]
        out: PathBuf,
        /// Fail if the files on disk differ, without writing.
        #[arg(long)]
        check: bool,
    },
}
fn parse_kind_limit(value: &str) -> std::result::Result<(concordance::DetailKind, u32), String> {
    let (kind, days) = value.split_once('=').ok_or("expected KIND=DAYS")?;
    let kind: concordance::DetailKind =
        serde_json::from_value(serde_json::Value::String(kind.into()))
            .map_err(|_| format!("unknown detail kind {kind}"))?;
    Ok((kind, days.parse().map_err(|_| "DAYS must be a number")?))
}
#[derive(Subcommand)]
enum ReviewAction {
    /// Set a pair's verdict and note in <dir>/review.json (the compare --out directory).
    Set {
        dir: PathBuf,
        /// Pair key, `screen.state`.
        key: String,
        #[arg(long, value_enum)]
        verdict: VerdictArg,
        #[arg(long)]
        note: Option<String>,
        /// Category of an accepted platform difference (see [ui] platform_categories).
        #[arg(long)]
        category: Option<String>,
        #[arg(long)]
        reviewer: Option<String>,
        /// Review date, YYYY-MM-DD.
        #[arg(long)]
        at: Option<String>,
        #[arg(long)]
        commit: Option<String>,
        #[arg(long)]
        baseline_commit: Option<String>,
    },
}
#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum CoarseAs {
    Stale,
    Review,
}
#[derive(Clone, Copy, ValueEnum)]
enum StatusArg {
    Implemented,
    Partial,
    Missing,
    NotApplicable,
}
#[derive(Clone, Copy, ValueEnum)]
enum VerdictArg {
    Unreviewed,
    Same,
    Differs,
    /// A capture-tooling difference; needs --note.
    Fixture,
    /// An accepted platform difference; needs --category and --note.
    Platform,
}
#[derive(clap::Args)]
struct Roots {
    /// Evidence checkout root, PLATFORM=PATH; repeat for multiple platforms.
    #[arg(long = "root", value_parser = parse_root)]
    roots: Vec<(String, PathBuf)>,
    /// Fail when a declared external checkout has not been supplied.
    #[arg(long)]
    require_roots: bool,
}
fn parse_gate_mode(value: &str) -> std::result::Result<concordance::GateMode, String> {
    match value {
        "enforce" => Ok(concordance::GateMode::Enforce),
        "report" => Ok(concordance::GateMode::Report),
        "off" => Ok(concordance::GateMode::Off),
        _ => Err("expected enforce, report or off".into()),
    }
}
fn parse_root(value: &str) -> std::result::Result<(String, PathBuf), String> {
    match value.split_once('=') {
        Some((platform, path)) if !platform.is_empty() && !path.is_empty() => {
            Ok((platform.into(), path.into()))
        }
        _ => Err("expected PLATFORM=PATH".into()),
    }
}
impl Roots {
    fn for_validation(self, repo: Option<PathBuf>) -> RootOptions {
        RootOptions {
            repo,
            roots: self.roots.into_iter().collect(),
            require_roots: self.require_roots,
        }
    }

    fn options(self, catalog: &Catalog) -> Result<RootOptions> {
        let options = RootOptions {
            repo: None,
            roots: self.roots.into_iter().collect::<BTreeMap<_, _>>(),
            require_roots: self.require_roots,
        }
        .with_env(catalog);
        for platform in options.roots.keys() {
            if !catalog.config.platforms.contains_key(platform) {
                return Err(format!("unknown platform: {platform}").into());
            }
        }
        if options.require_roots {
            for platform in catalog.config.external_roots.keys() {
                if !options.roots.contains_key(platform) {
                    return Err(format!(
                        "{platform}: root not supplied; use --root {platform}=<path>"
                    )
                    .into());
                }
            }
        }
        Ok(options)
    }
}
#[derive(Clone, Copy, ValueEnum)]
enum DriftFormat {
    Markdown,
    Json,
}
#[derive(Clone, Copy, ValueEnum)]
enum TrackFormatArg {
    Markdown,
    Json,
}
impl TrackFormatArg {
    fn format(self) -> TrackFormat {
        match self {
            Self::Markdown => TrackFormat::Markdown,
            Self::Json => TrackFormat::Json,
        }
    }
    /// The `--format` argument to repeat in a regenerate hint.
    fn flag(self) -> &'static str {
        match self {
            Self::Markdown => "",
            Self::Json => " --format json",
        }
    }
    fn extension(self) -> &'static str {
        match self {
            Self::Markdown => "md",
            Self::Json => "json",
        }
    }
}
/// Write generated output, or with `check` compare it exactly and fail when stale.
/// `regenerate` is the runnable command that rewrites `out`.
fn write_or_check(
    out: &std::path::Path,
    content: &str,
    check: bool,
    command: &str,
    regenerate: &str,
) -> Result<()> {
    if check {
        if fs::read_to_string(out).ok().as_deref() != Some(content) {
            return Err(format!(
                "stale {command} output: {}; regenerate with: {regenerate}",
                out.display()
            )
            .into());
        }
        println!("Current: {}", out.display());
    } else {
        fs::write(out, content)?;
        println!("Wrote {}", out.display());
    }
    Ok(())
}
#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Yaml,
    Json,
    Brief,
}
#[derive(Clone, Copy, ValueEnum)]
enum Native {
    Kotlin,
    Swift,
}
#[derive(Clone, Copy, ValueEnum)]
enum TokenPlatform {
    Css,
    Kotlin,
    Swift,
}
impl From<Native> for Language {
    fn from(value: Native) -> Self {
        match value {
            Native::Kotlin => Self::Kotlin,
            Native::Swift => Self::Swift,
        }
    }
}
fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Command::Chain { command } => {
            let result: Result<bool> = (|| match command {
                ChainCommand::List { catalog } => {
                    for chain in Catalog::load(catalog)?.chains {
                        println!("{}  {}", chain.id, chain.proves.join(", "));
                    }
                    Ok(true)
                }
                ChainCommand::Run(options) => concordance::chains::runner::run(*options),
                ChainCommand::Mutate {
                    catalog,
                    chain,
                    replace,
                    judge,
                    run_args,
                } => concordance::chains::mutation::mutate(
                    &catalog,
                    &chain,
                    &replace,
                    judge.as_deref(),
                    &run_args,
                ),
            })();
            match result {
                Ok(true) => {}
                Ok(false) => std::process::exit(1),
                Err(e) => {
                    eprintln!("error: {}", concordance::chains::diagnostic(&e.to_string()));
                    std::process::exit(2)
                }
            }
        }
        Command::Rollout {
            catalogs,
            platforms,
            evidence,
            json,
        } => {
            let report = concordance::rollout::plan(&catalogs, &platforms, evidence.as_deref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{report}");
            }
        }
        Command::Propose {
            dir,
            proposal,
            roots,
            repo,
            allow_reformat,
            strict,
        } => {
            let (patch, report) = concordance::proposal::preview(
                &dir,
                &proposal,
                allow_reformat,
                roots.for_validation(repo),
                strict,
            )?;
            eprintln!("{report}");
            print!("{patch}");
        }
        Command::Validate {
            dir,
            repo,
            roots,
            strict,
        } => {
            let (catalog, report) = Catalog::load_collect(&dir)?;
            let entries = catalog.entries.len();
            let areas = catalog.area_files.len();
            let report = catalog.finish_validation(report, roots.for_validation(repo), strict)?;
            println!("{report}");
            println!("Valid: {entries} entries in {areas} areas.");
        }
        Command::Drift {
            dir,
            roots,
            platform,
            since,
            to,
            format,
        } => {
            let catalog = Catalog::load(&dir)?;
            let options = roots.options(&catalog)?;
            let drift = catalog.drift(&options, platform.as_deref(), since.as_deref(), &to)?;
            match format {
                DriftFormat::Markdown => print!("{}", drift.markdown()),
                DriftFormat::Json => println!("{}", serde_json::to_string_pretty(&drift)?),
            }
        }
        Command::Report {
            dir,
            out,
            check,
            roots,
        } => {
            let catalog = Catalog::load(&dir)?;
            let out = out.unwrap_or_else(|| dir.join("parity.md"));
            let report = catalog.report_with_roots_at(&roots.options(&catalog)?, Some(&out))?;
            if check {
                if fs::read_to_string(&out).ok().as_deref() != Some(&report) {
                    return Err(format!(
                        "stale report: {}; regenerate with report --out {}",
                        out.display(),
                        out.display()
                    )
                    .into());
                }
                println!("Current: {}", out.display());
            } else {
                fs::write(&out, report)?;
                println!("Wrote {}", out.display());
            }
        }
        Command::Track {
            dir,
            out,
            check,
            format,
            today,
        } => {
            let catalog = Catalog::load(&dir)?;
            let content = catalog.track(today.as_deref())?.render(format.format())?;
            let out = out.unwrap_or_else(|| dir.join(format!("tracker.{}", format.extension())));
            let regenerate = format!(
                "concordance track {}{}{} --out {}",
                shell_word(&dir.display().to_string()),
                format.flag(),
                today
                    .as_deref()
                    .map(|t| format!(" --today {}", shell_word(t)))
                    .unwrap_or_default(),
                shell_word(&out.display().to_string())
            );
            write_or_check(&out, &content, check, "track", &regenerate)?;
        }
        Command::Area {
            dir,
            section,
            library,
            name,
            surface,
        } => {
            let area = Catalog::load(dir)?.agent_area(
                &section,
                &name,
                library.as_deref(),
                surface.as_deref(),
            )?;
            println!("{}", serde_json::to_string_pretty(&area)?);
        }
        Command::Controls {
            dir,
            serve,
            cli,
            cli_arg,
            mcp,
            mcp_arg,
            mcp_env,
        } => {
            let manifest = concordance::controls::manifest(&Catalog::load(dir)?);
            if serve {
                serve_controls(&manifest, cli, cli_arg, mcp, mcp_arg, mcp_env)?;
            } else {
                println!("{}", serde_json::to_string_pretty(&manifest)?);
            }
        }
        Command::Log(args) => concordance::log::run(args)?,
        Command::Suite {
            suite,
            out,
            check,
            format,
            today,
        } => {
            let loaded = Suite::load(&suite)?;
            let content = loaded.view(today.as_deref())?.render(format.format())?;
            let out = out.unwrap_or_else(|| {
                loaded
                    .directory
                    .join(format!("suite.{}", format.extension()))
            });
            let regenerate = format!(
                "concordance suite {}{}{} --out {}",
                shell_word(&suite.display().to_string()),
                format.flag(),
                today
                    .as_deref()
                    .map(|t| format!(" --today {}", shell_word(t)))
                    .unwrap_or_default(),
                shell_word(&out.display().to_string())
            );
            write_or_check(&out, &content, check, "suite", &regenerate)?;
        }
        Command::Tokens { dir, platform, out } => {
            Catalog::load(&dir)?;
            let tokens = Tokens::load(&dir)?;
            let result = match platform {
                TokenPlatform::Css => tokens.write_css(&dir.display().to_string(), &out)?,
                TokenPlatform::Kotlin => tokens.write_native(Language::Kotlin, &out)?,
                TokenPlatform::Swift => tokens.write_native(Language::Swift, &out)?,
            };
            print_generation(result);
        }
        Command::CapturePlan {
            dir,
            platform,
            language,
            captures,
            out,
            coverage,
        } => {
            let ui = UiCatalog::load(&dir)?;
            if coverage {
                let captures = captures.unwrap_or_else(|| dir.join("captures"));
                let platforms: Vec<&str> = platform.split(',').map(str::trim).collect();
                print!("{}", ui.coverage(&captures, &platforms)?.markdown(&ui));
                return Ok(());
            }
            let language = match language {
                Some(language) => language,
                None => match platform.as_str() {
                    "ios" | "swift" => Native::Swift,
                    "android" | "kotlin" => Native::Kotlin,
                    _ => return Err("use --language swift|kotlin for this platform".into()),
                },
            };
            print!("{}", ui.capture_plan(&platform)?);
            let captures = captures.unwrap_or_else(|| dir.join("captures"));
            let out = out.unwrap_or_else(|| dir.join("capture-tests").join(&platform));
            let result = ui.capture_stubs(&platform, language.into(), &captures, &out)?;
            // stdout remains a machine-readable plan.
            eprintln!(
                "{} created; {} unchanged; {} existing files preserved.",
                result.created.len(),
                result.unchanged.len(),
                result.preserved.len()
            );
            for path in result.preserved {
                eprintln!("Preserved: {}", path.display());
            }
        }
        Command::Compare {
            dir,
            captures,
            baseline,
            target,
            out,
            check,
        } => {
            let ui = UiCatalog::load(&dir)?;
            let baseline = baseline
                .as_deref()
                .unwrap_or(&ui.catalog.config.report.baseline);
            let target = target
                .as_deref()
                .unwrap_or(&ui.catalog.config.report.target);
            let comparison = ui.compare(&captures, baseline, target, Some(&out))?;
            if let Some(warning) = &comparison.fixture_warning {
                eprintln!("WARNING: {warning}");
            }
            print!("{}", comparison.summary());
            println!("Report: {}", out.join("index.html").display());
            if check && comparison.failed() {
                return Err(
                    "UI comparison failed: structural or token failures; see report".into(),
                );
            }
        }
        Command::Anchors {
            action:
                AnchorsAction::Suggest {
                    dir,
                    id,
                    roots,
                    platform,
                },
        } => {
            let catalog = Catalog::load(&dir)?;
            let options = roots.options(&catalog)?;
            let suggestions = catalog.suggest_anchors(&options, &id, platform.as_deref())?;
            println!("## Anchor suggestions for `{id}`\n");
            if suggestions.is_empty() {
                println!(
                    "No file-level evidence to anchor (or the platform roots were not supplied)."
                );
            }
            for s in suggestions {
                match &s.suggestion {
                    Some(anchor) => println!(
                        "- {} `{}` → `{anchor}` ({})",
                        s.platform,
                        s.reference,
                        s.evidence.join(", ")
                    ),
                    None => println!(
                        "- {} `{}`: {}",
                        s.platform,
                        s.reference,
                        s.evidence.join(", ")
                    ),
                }
            }
        }
        Command::Gate {
            dir,
            roots,
            platform,
            base,
            head,
            patch,
            message_file,
            repo,
            summary,
            files,
            surfaces,
        } => {
            let outcome = (|| -> Result<concordance::GateReport> {
                let catalog = Catalog::load(&dir)?;
                let mut options = roots.options(&catalog)?;
                options.repo = repo;
                let input = match (base, head, patch) {
                    (Some(base), Some(head), None) => concordance::GateInput::Range { base, head },
                    (None, None, Some(patch)) => concordance::GateInput::Patch {
                        patch: fs::read_to_string(patch)?,
                        message: match message_file {
                            Some(path) => fs::read_to_string(path)?,
                            None => String::new(),
                        },
                    },
                    _ => return Err("pass --base and --head, or --patch".into()),
                };
                {
                    let defaults = catalog.gate_modes(&platform);
                    let modes = concordance::GateModes {
                        files: files.unwrap_or(defaults.files),
                        surfaces: surfaces.unwrap_or(defaults.surfaces),
                    };
                    catalog.gate_scoped(&options, &platform, &input, Some(modes))
                }
            })();
            match outcome {
                Ok(report) => {
                    let markdown = report.markdown();
                    print!("{markdown}");
                    if let Some(path) = summary {
                        let previous = fs::read_to_string(&path).unwrap_or_default();
                        fs::write(&path, previous + &markdown)?;
                    }
                    if !report.passed {
                        std::process::exit(1);
                    }
                }
                Err(error) => {
                    eprintln!("error: {error}");
                    std::process::exit(2);
                }
            }
        }
        Command::Sync {
            dir,
            roots,
            platform_from,
            platform_to,
            to,
            tasks_dir,
            captures,
            issues,
            label,
            apply,
            coarse_as,
        } => {
            let catalog = Catalog::load(&dir)?;
            let options = roots.options(&catalog)?;
            if issues.as_deref().is_some_and(|i| i != "gh") {
                return Err("--issues supports only gh".into());
            }
            let report = catalog.sync(
                &options,
                &concordance::SyncOptions {
                    from: platform_from,
                    to_platform: platform_to,
                    to,
                    tasks_dir,
                    captures,
                    issues: issues.is_some(),
                    label,
                    apply,
                    coarse_as_stale: coarse_as == CoarseAs::Stale,
                },
            )?;
            print!("{}", report.markdown());
        }
        Command::VersionCheck {
            dir,
            roots,
            platform,
            repo,
        } => {
            let outcome = (|| -> Result<concordance::VersionReport> {
                let catalog = Catalog::load(&dir)?;
                let mut options = roots.options(&catalog)?;
                options.repo = repo;
                catalog.version_check(&options, platform.as_deref())
            })();
            match outcome {
                Ok(report) => {
                    print!("{}", report.markdown());
                    if !report.passed() {
                        std::process::exit(1);
                    }
                }
                Err(error) => {
                    eprintln!("error: {error}");
                    std::process::exit(2);
                }
            }
        }
        Command::GateRelease {
            dir,
            roots,
            skip_version,
            repo,
            platform,
            max_age_days,
            max_age_days_for,
            today,
        } => {
            type Outcome = (
                Vec<concordance::ReleaseFinding>,
                Option<concordance::VersionReport>,
                Vec<concordance::SurfaceReleaseFinding>,
            );
            let outcome = (|| -> Result<Outcome> {
                let catalog = Catalog::load(&dir)?;
                let today = today.unwrap_or_else(concordance::today);
                let findings = catalog.gate_release(
                    &platform,
                    max_age_days,
                    &max_age_days_for.into_iter().collect(),
                    &today,
                )?;
                let version = if skip_version || catalog.config.version.is_none() {
                    None
                } else {
                    let mut options = roots.options(&catalog)?;
                    options.repo = repo;
                    Some(catalog.version_check(&options, Some(&platform))?)
                };
                let surfaces = catalog.gate_release_surfaces(&platform);
                Ok((findings, version, surfaces))
            })();
            let (findings, version, surface_gaps) = match outcome {
                Ok(outcome) => outcome,
                Err(error) => {
                    eprintln!("error: {error}");
                    std::process::exit(2);
                }
            };
            let version_failed = version.as_ref().is_some_and(|v| !v.passed());
            if findings.is_empty() {
                println!(
                    "## Release gate: {platform}\n\nPassed: no stale records beyond their limit."
                );
            } else {
                println!("## Release gate: {platform}\n\nFailed: {} stale record(s) beyond their limit without an intended difference.\n\n| Record | Stale since | Age (days) | Limit (days) |\n| --- | --- | ---: | ---: |", findings.len());
                for f in &findings {
                    println!(
                        "| `{}` | {} | {} | {} |",
                        f.label,
                        f.since_date.as_deref().unwrap_or("unknown"),
                        f.age_days
                            .map(|a| a.to_string())
                            .unwrap_or_else(|| "?".into()),
                        f.limit_days
                    );
                }
            }
            if !surface_gaps.is_empty() {
                println!("\nFailed: {} gap(s) on surfaces with `release = \"required\"`.\n\n| Record | Surface | Status |\n| --- | --- | --- |", surface_gaps.len());
                for g in &surface_gaps {
                    println!("| `{}` | `{}` | {} |", g.label, g.surface, g.status);
                }
            }
            if let Some(version) = &version {
                print!("\n{}", version.markdown());
            }
            if !findings.is_empty() || version_failed || !surface_gaps.is_empty() {
                std::process::exit(1);
            }
        }
        Command::Waivers {
            dir,
            roots,
            platform,
            base,
            head,
            repo,
            format,
        } => {
            let catalog = Catalog::load(&dir)?;
            let mut options = roots.options(&catalog)?;
            options.repo = repo;
            let root = match &platform {
                Some(p) => catalog
                    .platform_root(p, &options)?
                    .ok_or_else(|| format!("{p}: root not supplied; use --root {p}=<path>"))?,
                None => dir.clone(),
            };
            let list = concordance::waivers(&root, &base, &head)?;
            match format {
                ScanFormat::Markdown => print!("{}", concordance::waivers_markdown(&list)),
                ScanFormat::Json => println!("{}", serde_json::to_string_pretty(&list)?),
            }
        }
        Command::Surfaces {
            action:
                SurfacesAction::Scan {
                    dir,
                    roots,
                    platform,
                    revision,
                    repo,
                    format,
                    strict,
                },
        } => {
            let outcome = (|| -> Result<Vec<concordance::ScanReport>> {
                let catalog = Catalog::load(&dir)?;
                let mut options = roots.options(&catalog)?;
                options.repo = repo;
                let platforms: Vec<String> = if platform.is_empty() {
                    catalog.config.surface_scan.keys().cloned().collect()
                } else {
                    platform
                };
                if platforms.is_empty() {
                    return Err("no [surface_scan.<platform>] sections in catalog.toml".into());
                }
                let mut reports = Vec::new();
                for p in &platforms {
                    reports.push(catalog.scan_surfaces(&options, p, revision.as_deref())?);
                }
                if matches!(format, ScanFormat::Markdown) {
                    for (i, r) in reports.iter().enumerate() {
                        if i > 0 {
                            println!();
                        }
                        print!("{}", r.markdown(catalog.config.report.label(&r.platform)));
                    }
                }
                Ok(reports)
            })();
            match outcome {
                Ok(reports) => {
                    if matches!(format, ScanFormat::Json) {
                        println!("{}", serde_json::to_string_pretty(&reports)?);
                    }
                    if reports.iter().any(|r| r.failed(strict)) {
                        std::process::exit(1);
                    }
                }
                Err(error) => {
                    eprintln!("error: {error}");
                    std::process::exit(2);
                }
            }
        }
        Command::Strings {
            action:
                StringsAction::Export {
                    dir,
                    from,
                    keys_from_catalog,
                    match_text,
                    platform,
                    app,
                    out,
                    check,
                },
        } => {
            if !keys_from_catalog {
                return Err("pass --keys-from-catalog (the only supported key source)".into());
            }
            if platform != "android" {
                return Err("strings export supports --platform android only".into());
            }
            let catalog = Catalog::load(&dir)?;
            let app = app.unwrap_or_else(|| {
                catalog
                    .directory
                    .canonicalize()
                    .ok()
                    .and_then(|d| d.file_name().map(|f| f.to_string_lossy().into_owned()))
                    .unwrap_or_else(|| "app".into())
            });
            let result = catalog.export_strings(&from, &app, &out, match_text)?;
            let mut stale = Vec::new();
            for (path, contents) in &result.files {
                if check {
                    if fs::read_to_string(path).ok().as_deref() != Some(contents.as_str()) {
                        stale.push(path.display().to_string());
                    }
                } else {
                    if let Some(parent) = path.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    fs::write(path, contents)?;
                }
            }
            println!(
                "{} keys in {} file(s); {} missing from the string catalog; {} with unsupported variations.",
                result.keys,
                result.files.len(),
                result.missing.len(),
                result.unsupported.len()
            );
            for key in &result.missing {
                eprintln!("missing: {key:?}");
            }
            for key in &result.unsupported {
                eprintln!("unsupported variations (not exported): {key:?}");
            }
            if !stale.is_empty() {
                return Err(format!("stale string resources: {}", stale.join(", ")).into());
            }
        }
        Command::RebaseAnchors {
            dir,
            roots,
            to,
            from,
            platform,
            write,
            allow_reformat,
            format,
        } => {
            let catalog = Catalog::load(&dir)?;
            let options = roots.options(&catalog)?;
            let platform = platform.unwrap_or_else(|| catalog.config.report.baseline.clone());
            let report = catalog.rebase_anchors(
                &options,
                &platform,
                from.as_deref(),
                &to,
                write,
                allow_reformat,
            )?;
            match format {
                DriftFormat::Markdown => print!("{}", report.markdown()),
                DriftFormat::Json => println!("{}", serde_json::to_string_pretty(&report)?),
            }
        }
        Command::Set {
            dir,
            target,
            platform,
            status,
            implemented_by,
            gap,
            notes,
            blocked_by,
            clear,
            intended,
            stale,
            reviewed_unchanged,
            tasks_dir,
            closing_commit,
            unset,
            allow_reformat,
        } => {
            use concordance::Status;
            let request = concordance::SetRequest {
                target: target.clone(),
                platform,
                status: status.map(|s| match s {
                    StatusArg::Implemented => Status::Implemented,
                    StatusArg::Partial => Status::Partial,
                    StatusArg::Missing => Status::Missing,
                    StatusArg::NotApplicable => Status::NotApplicable,
                }),
                implemented_by,
                gap,
                notes,
                blocked_by,
                clear,
                intended,
                stale,
                reviewed_unchanged,
                tasks_dir,
                closing_commit,
                unset,
                allow_reformat,
            };
            let outcome = Catalog::set_record(&dir, &request)?;
            println!(
                "{} {}",
                if outcome.changed {
                    "Updated"
                } else {
                    "Unchanged:"
                },
                outcome.file.display()
            );
            if let Some(note) = &outcome.closed {
                println!("{note}");
            }
            for warning in outcome.warnings {
                eprintln!(
                    "warning: {} {} {}: {}",
                    warning.entry, warning.platform, warning.reference, warning.message
                );
            }
        }
        Command::Review {
            action:
                ReviewAction::Set {
                    dir,
                    key,
                    verdict,
                    note,
                    category,
                    reviewer,
                    at,
                    commit,
                    baseline_commit,
                },
        } => {
            use concordance::ui::{Review, Verdict};
            let path = dir.join("review.json");
            let mut review = Review::load(&path)?;
            review.set(
                &key,
                match verdict {
                    VerdictArg::Unreviewed => Verdict::Unreviewed,
                    VerdictArg::Same => Verdict::Same,
                    VerdictArg::Differs => Verdict::Differs,
                    VerdictArg::Fixture => Verdict::Fixture,
                    VerdictArg::Platform => Verdict::Platform,
                },
                note.as_deref(),
                category.as_deref(),
            )?;
            if let Some(reviewer) = reviewer {
                review.reviewer = reviewer;
            }
            if let Some(at) = at {
                if !concordance::schema::valid_date(&at) {
                    return Err("--at must be YYYY-MM-DD".into());
                }
                review.at = at;
            }
            for (field, value) in [
                (&mut review.commit, commit),
                (&mut review.baseline_commit, baseline_commit),
            ] {
                if let Some(value) = value {
                    if !concordance::schema::valid_commit(&value) {
                        return Err(format!("invalid commit {value:?}").into());
                    }
                    *field = Some(value);
                }
            }
            review.save(&path)?;
            println!("Updated {} in {}", key, path.display());
        }
        Command::Verify {
            dir,
            review,
            captures,
            out,
        } => {
            let ui = UiCatalog::load(&dir)?;
            let review = concordance::ui::Review::load(&review)?;
            let captures = captures.unwrap_or_else(|| dir.join("captures"));
            let outcome = ui.verify_review(&review, &captures)?;
            let patch = outcome.patch()?;
            match out {
                Some(out) => {
                    if out.exists() {
                        return Err(
                            format!("{} exists; choose a new patch path", out.display()).into()
                        );
                    }
                    fs::write(&out, patch)?;
                    eprintln!("Wrote proposed patch {}", out.display());
                }
                None => print!("{patch}"),
            }
            eprintln!("{}", outcome.summary());
        }
        Command::UiReport {
            dir,
            roots,
            captures,
            baseline,
            out,
            review,
            check,
        } => {
            let ui = UiCatalog::load(&dir)?;
            let debt = match review {
                Some(path) => concordance::ui::Review::load(&path)?.tooling_debt_markdown(),
                None => String::new(),
            };
            let captures = captures.unwrap_or_else(|| dir.join("captures"));
            let baseline = baseline
                .as_deref()
                .unwrap_or(&ui.catalog.config.report.baseline);
            let options = roots.options(&ui.catalog)?;
            let out = out.unwrap_or_else(|| dir.join("parity.md"));
            let report = ui.ui_report_at(&captures, baseline, Some(&out))?
                + &ui.catalog.surfaces_section()
                + &ui.catalog.evidence_roots_section(&options)?
                + &ui.catalog.baseline_drift_section(&options)?
                + &debt;
            if check {
                if fs::read_to_string(&out).ok().as_deref() != Some(&report) {
                    return Err(format!("stale UI report: {}", out.display()).into());
                }
            } else {
                fs::write(&out, report)?;
            }
            println!(
                "{} {}",
                if check { "Current:" } else { "Wrote" },
                out.display()
            );
        }
        Command::Entry {
            dir,
            id,
            format,
            roots,
            details,
        } => {
            let catalog = Catalog::load(dir)?;
            roots.options(&catalog)?;
            match format {
                Format::Yaml => print!("{}", serde_yaml::to_string(catalog.entry(&id)?)?),
                Format::Json => println!("{}", serde_json::to_string_pretty(catalog.entry(&id)?)?),
                Format::Brief => print!("{}", catalog.brief_with(&id, details)?),
            }
        }
        Command::Next {
            dir,
            roots,
            platform,
            area,
            limit,
            details,
            include_blocked,
            surface,
            no_surfaces,
        } => {
            let catalog = Catalog::load(dir)?;
            roots.options(&catalog)?;
            let filter = match (surface, no_surfaces) {
                (Some(s), _) => concordance::SurfaceFilter::Only(s),
                (None, true) => concordance::SurfaceFilter::None,
                (None, false) => concordance::SurfaceFilter::All,
            };
            let blocked = catalog.blocked_entries(&platform);
            let mark = |keys: Option<&std::collections::BTreeSet<String>>| -> String {
                keys.filter(|k| !k.is_empty())
                    .map(|k| {
                        format!(
                            " [blocked: {}]",
                            k.iter().cloned().collect::<Vec<_>>().join(", ")
                        )
                    })
                    .unwrap_or_default()
            };
            for entry in catalog.next_queue(
                &platform,
                area.as_deref(),
                limit,
                details,
                include_blocked,
                &filter,
            )? {
                println!(
                    "{}\t{}\t{}\t{}{}",
                    entry.id,
                    entry.impact.as_str(),
                    entry.platforms[&platform].status.as_str(),
                    entry.title,
                    mark(blocked.get(&entry.id))
                );
                // Same four columns: entry@surface, surface, status, surface title.
                for cell in catalog.queued_surface_gaps(entry, &platform, &filter, include_blocked)
                {
                    let keys: std::collections::BTreeSet<String> = cell
                        .record
                        .map(|r| {
                            catalog
                                .open_blockers(r)
                                .into_iter()
                                .map(str::to_owned)
                                .collect()
                        })
                        .unwrap_or_default();
                    println!(
                        "{}\tsurface\t{}\t{}{}",
                        cell.label(),
                        cell.status(),
                        catalog.config.surfaces[cell.surface].title(cell.surface),
                        mark(Some(&keys))
                    );
                }
                if details {
                    // Same four columns: entry#detail, detail:kind, status, spec with numbers.
                    for detail in catalog.open_details(entry, &platform) {
                        let keys: std::collections::BTreeSet<String> = detail
                            .platforms
                            .get(&platform)
                            .map(|p| {
                                catalog
                                    .open_blockers(p)
                                    .into_iter()
                                    .map(str::to_owned)
                                    .collect()
                            })
                            .unwrap_or_default();
                        if !include_blocked && !keys.is_empty() {
                            continue;
                        }
                        let numbers = detail.spec.numbers();
                        println!(
                            "{}#{}\tdetail:{}\t{}\t{}{}{}",
                            entry.id,
                            detail.id,
                            detail.kind.as_str(),
                            detail
                                .platforms
                                .get(&platform)
                                .map(|p| p.status.as_str())
                                .unwrap_or("unrecorded"),
                            detail.spec.text,
                            if numbers.is_empty() {
                                String::new()
                            } else {
                                format!(" [{numbers}]")
                            },
                            mark(Some(&keys))
                        );
                    }
                }
            }
        }
        Command::Ids {
            dir,
            platform,
            out,
            package,
        } => {
            let catalog = Catalog::load(dir)?;
            fs::write(
                &out,
                catalog.identifiers(platform.into(), package.as_deref())?,
            )?;
            println!(
                "Wrote {} identifiers to {}",
                catalog.entries.len(),
                out.display()
            );
        }
        Command::Init {
            repo,
            app,
            out,
            scopes,
            dry_run,
        } => {
            let plan = concordance::adopt::plan_init(&concordance::adopt::InitOptions {
                repo,
                app,
                out,
                scopes,
            })?;
            if !dry_run {
                plan.apply()?;
            }
            print!("{}", plan.render(dry_run));
        }
        Command::Inventory {
            dir,
            roots,
            repo,
            platform,
            uncatalogued,
            format,
        } => {
            let catalog = Catalog::load_for_inventory(&dir)?;
            let mut options = roots.options(&catalog)?;
            options.repo = repo;
            let mut inventory = catalog.inventory(&options, platform.as_deref())?;
            if uncatalogued {
                inventory = inventory.uncatalogued();
            }
            match format {
                DriftFormat::Markdown => print!("{}", inventory.markdown()),
                DriftFormat::Json => println!("{}", serde_json::to_string_pretty(&inventory)?),
            }
        }
        Command::PlanAudit {
            dir,
            roots,
            repo,
            platform,
            target,
            out,
            area,
        } => {
            let catalog = Catalog::load(&dir)?;
            let mut options = roots.options(&catalog)?;
            options.repo = repo;
            let result = catalog.plan_audit(
                &options,
                &concordance::AuditOptions {
                    platform,
                    target,
                    area,
                    dir: dir.display().to_string(),
                },
                out.as_deref(),
            )?;
            println!(
                "{} created; {} unchanged; {} existing briefs preserved.",
                result.created.len(),
                result.unchanged.len(),
                result.preserved.len()
            );
            for path in result.created {
                println!("Created: {}", path.display());
            }
            for path in result.preserved {
                eprintln!("Preserved: {}", path.display());
            }
        }
        Command::Guide { dir } => {
            let catalog = Catalog::load(&dir)?;
            print!("{}", catalog.guide(&dir.display().to_string()));
        }
        Command::Journeys { dir, platform, out } => {
            let catalog = Catalog::load(dir)?;
            let result = catalog.journeys(platform.into(), &out)?;
            println!(
                "{} created; {} unchanged; {} existing files preserved.",
                result.created.len(),
                result.unchanged.len(),
                result.preserved.len()
            );
            for path in result.preserved {
                eprintln!("Preserved: {}", path.display());
            }
        }
    }
    Ok(())
}
fn print_generation(result: concordance::JourneyResult) {
    println!(
        "{} created; {} unchanged; {} existing files preserved.",
        result.created.len(),
        result.unchanged.len(),
        result.preserved.len()
    );
    for path in result.preserved {
        eprintln!("Preserved: {}", path.display());
    }
}
/// Quote a path for a copy-pasteable shell command when it needs quoting.
fn shell_word(text: &str) -> String {
    if !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-+=:,@".contains(&b))
    {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}
fn main() {
    if let Err(error) = run(Cli::parse()) {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

fn serve_controls(
    manifest: &serde_json::Value,
    cli: Option<String>,
    cli_args: Vec<String>,
    mcp: Option<String>,
    mcp_args: Vec<String>,
    mcp_env: Vec<String>,
) -> Result<()> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    if cli.is_none() && mcp.is_none() {
        return Err("--serve needs --cli or --mcp".into());
    }
    let config = serde_json::to_vec(&serde_json::json!({
        "manifest": manifest, "cli": cli, "cli_args": cli_args, "mcp": mcp, "mcp_args": mcp_args, "mcp_env": mcp_env,
        "html": include_str!("controls/page.html"), "script": include_str!("controls/page.js")
    }))?;
    let mut host = Command::new("python3")
        .args(["-c", include_str!("controls/host.py")])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("starting Python control host: {e}"))?;
    let sent = host
        .stdin
        .take()
        .ok_or("missing control host stdin")?
        .write_all(&config);
    let status = host.wait()?;
    sent?;
    if !status.success() {
        return Err(format!("control host exited with {status}").into());
    }
    Ok(())
}
