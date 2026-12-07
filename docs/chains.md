# Interaction chains

A chain describes a sequence of actions and the observations that establish their
behavior. Place one or more chains in each YAML file directly under `chains/`,
beside the catalog's `catalog/` directory. Each chain has a unique `id`, a
nonempty `proves` list of catalog entry IDs, and ordered `steps`.

```sh
concordance validate tests/chains
concordance chain list tests/chains
concordance chain run tests/chains
concordance chain run tests/chains --chain log.reject-references --format json --out steps.json
concordance chain run examples/controls --cli ./examples/controls/counter.py
```

For the MCP example, select a Python interpreter with the MCP v1 SDK. The client
in Concordance speaks newline-delimited JSON-RPC over stdio. It initializes the
server, sends the initialized notification, and reuses the session for tool calls
within the chain. This command exercises the CLI and the SDK server in separate
fresh directories, including the refusal of the unsupported unit `lines`.

```sh
uv run --with 'mcp>=1.12,<2' -- concordance chain run examples/controls \
  --via both --cli ./examples/controls/counter.py \
  --mcp ./examples/controls/counter.py --mcp-arg=--mcp
```

On a machine without the SDK, the CLI chain still runs independently. To
exercise only the optional MCP transport with the active Python environment:

```sh
if python3 -c 'from mcp.server.fastmcp import FastMCP' 2>/dev/null; then
  concordance chain run examples/controls --via mcp --mcp python3 \
    --mcp-arg "$PWD/examples/controls/counter.py" --mcp-arg=--mcp
else
  echo 'SKIP text.count-words [mcp]: Python MCP v1 SDK unavailable'
fi
```

## Initial state and steps

Each run starts in an empty temporary directory. `given.fixture` copies a
directory relative to the chain file into it. Use synthetic fixture trees with
ordinary files and directories. `given.git.date` initializes a main branch and
commits the fixture with fixed author, committer and timestamps. Invocations
isolate Git configuration from the user's settings. `given.clock` supplies
`CONCORDANCE_TODAY` and supplies `--today` for track, suite and gate-release
unless the step explicitly sets it.

```yaml
- id: tracker.read
  proves: [tracker.view]
  given:
    fixture: fixtures/app
    git: {date: "2026-11-01T00:00:00Z"}
    clock: "2026-11-22"
  steps:
    - run: [track, ., --format, json]
      keep: {release: "$.releases[0].id"}
      expect: {exit: 0, json: {"$.releases[0].id": "{release}"}}
```

A `run` step invokes this Concordance binary with literal argv. A `do` step
selects a catalog entry with a control and supplies its fields in `with`.
The CLI uses the control's argv and optional JSON stdin. MCP uses its tool name
and argument object. Executable paths and fixed startup arguments come from the
caller. Use absolute paths for script arguments passed to an interpreter because
the working directory is the fixture. Treat catalogs you execute as code.

CLI results are parsed as JSON when possible. Other results are text with final
newlines removed. For `track --format json`, the result is the generated JSON
document. MCP uses structured content when supplied, including the scalar
`result` wrapper used by FastMCP, or the text from a single text block.
`keep` extracts values before the current step's expectations. A whole
`{name}` preserves the JSON type, and embedded references and argv use text.
Variables are local to one chain and transport. A path starts with `$`, followed
by any combination of `.key`, zero-based `[0]`, and `[key=value]` selecting
the first matching array element. Missing paths fail even when the expected
value is null.

| Expectation | Observation |
| --- | --- |
| `exit` | Exact process exit code for a CLI invocation |
| `ok`, `refused` | Success, or an application refusal from a control (see Refusals) |
| `result` | Exact JSON value or text |
| `json` | Map of result paths to expected values |
| `files` | Map of relative paths to `exists`, `contains`, and/or `json` checks |
| `unchanged` | Paths whose bytes, including absence, must match the pre-step snapshot |
| `stdout`, `stderr` | `contains` and/or `not_contains` for plain CLI output |
| `result_file` | Compare a JSON result to a fixture's .json file, or raw stdout to a text golden |

### Refusals

A refusal is the application saying no, not any failure. Over the CLI, a control
declares the exit codes it refuses with, `refusal: {exit: [3]}`, and only those
count: a crash, a signal or any other exit code fails a `refused: true` step.
`validate` rejects a chain that expects `refused` from a CLI-bound control with no
declared refusal, and `refused` on a `run` step (use `exit`). Over MCP, only a tool
result with `isError: true` is a refusal; every JSON-RPC error, including invalid
params, is a transport error. `runner.crash-is-not-refusal` proves both CLI cases.

Steps expect success by default. A failed assertion stops the current chain and
marks later steps as unrun. Other selected chains and transports run independently.
Exit 0 means all passed, 1 means an assertion failed, and 2 signals a setup,
definition or invocation error. Errors in the catalog or chain files stop the
command before anything runs. An invocation error (a tool that cannot start, an MCP
timeout or JSON-RPC error, a control without the binding the run needs) fails that
step as "invocation error", stops its chain and lets the other chains run; the
report and any record are still written, then the command exits 2. Repeat `--chain` to select several IDs.

## Testing the runner with chains

The only Rust bootstrap for the chain runner is `concordance_journeys_pass` in
`tests/interaction_chains.rs`. It runs `concordance chain run tests/chains` and
checks the exit status. The runner's behavioral assertions live in chains.

The suite's `catalog.toml` adds `extra_chain_files = ["runner.yaml"]` to the
usual direct children of `chains/`. These paths are relative to the catalog.
Both validation and execution use this list and the same nonrecursive discovery.
The seven chains in `tests/chains/runner.yaml` copy `fixtures/runner/` into a
fresh directory and invoke the running binary there.

- `runner.list` checks the complete text listing of the three runnable fixture chains.
- `runner.pass` checks exit 0 and the passing step in the JSON report.
- `runner.fail` checks exit 1, the failed invocation, its expectation error and the unrun next step.
- `runner.validate` checks the diagnostic naming the invalid chain and the unknown entry.
  The invalid chain has its own catalog under `fixtures/runner/invalid/` because a
  catalog validates every chain before applying a `--chain` filter.
- `runner.keep` checks the resolved argv in the JSON report after a fixture step
  keeps an entry ID and uses it in a second invocation.
- `runner.refusal-declared` checks that a control's declared refusal exit code passes `refused: true`.
- `runner.crash-is-not-refusal` checks that an uncaught exception and a SIGKILL both fail `refused: true`.

## Run evidence

`--record FILE --by MEMBER` writes a version 1 project check. `--by` (required)
is the author id, `--by-kind` is `agent` (default), `human` or `automation`,
`--principal` defaults to `--by`, and `--model`, `--harness` and `--account`
default to `unknown`. Each chain and transport has a
unit with a journey step per declared step and the SHA-256 of the chain file as
file evidence. The record names the catalog repository, its HEAD and clean/dirty
state at the start, the runner's binary version and SHA-256, and the outcomes. A
dirty tree also records the SHA-256 of `git diff HEAD --binary` (streamed, with
external diff, textconv, colour, renames and prefixes pinned so local Git settings do
not change it) and the untracked files in `environment.notes`, so the record names the code that ran. It uses the
claim ID `interaction-chains`. The record is unsigned and can be examined with
the existing [project record tools](project-record.md).

## Five CLI journeys

Counts include the Rust test attribute and closing brace, or the YAML chain ID
through its final expectation. Shared helpers, fixtures and golden files are
excluded on both sides. Each row ran against a passing baseline and then a source
copy with one fault. The original Rust test ran against that same edited copy.

| Original Rust test | Rust lines | Chain ID | YAML lines | Fault caught by both |
| --- | ---: | --- | ---: | --- |
| `init_dry_run_plans_without_writing` | 9 | `init.preview` | 6 | Yes — dropped Android detection |
| `init_skips_build_and_dependency_folders` | 13 | `init.ignore-generated` | 8 | Yes — scanned node_modules and detected a spurious web platform |
| `inventory_markdown_and_json` | 25 | `inventory.formats` | 11 | Yes — zeroed the cited-file count |
| `guide_prints_the_kit` | 5 | `guide.kit` | 6 | Yes — changed the guide's Layout heading |
| `report_rejects_unknown_references` | 23 | `log.reject-references` | 16 | Yes — removed the unknown-issue diagnostic |

```sh
concordance chain mutate tests/chains --chain guide.kit \
  --replace 'src/adopt.rs:## Layout:## Other'
```

Options after `--` go to each `chain run`, so chains with `do` steps can be
mutated. Relative paths resolve against the root of the copy, so a mutated tool
script is the one that runs:

```sh
concordance chain mutate examples/controls --chain text.count-words \
  --replace 'examples/controls/counter.py:sys.exit(3):sys.exit(1)' \
  -- --cli ./examples/controls/counter.py
```

Mutation copies tracked and non-ignored untracked files from the Git working
tree. It builds the unmodified copy and checks the baseline, replaces exactly
one occurrence in the named file, rebuilds, and runs the selected chain. Paths
are relative to the repository root. FILE and OLD cannot contain colons.
A failing baseline or broken build is an error. A caught fault exits 0 and a
surviving fault exits 1. Each copy has its own Cargo output directory so compiled tests resolve their fixture paths in that copy. Both directories are removed on return. On the studio
Mac run mutation inside the usual Concordance Pressroom lane.

### A mutation of the runner itself

From the repository root on the studio Mac, this command discards the result
of each JSON path comparison in the copied runner:

```sh
pressroom run --lane concordance --toolchain rust-1.99.1 --holder codex-chains -- \
  cargo run --quiet -- chain mutate tests/chains --chain runner.fail \
  --replace 'src/chains/runner.rs:check(want, path(Some(actual), p)?, p)?:let _ = check(want, path(Some(actual), p)?, p);'
```

The baseline passed. The edited binary ran both layers. Its inner
`fixture.fail` accepted the wrong entry ID and exited 0. The outer chain
still checked the subprocess exit status, independently of JSON comparison.
Mutation printed `caught` and exited 0. Its step diagnostic was:

```text
step 1 ["chain","run",".","--chain","fixture.fail","--format","json"]: "exit: expected 1, actual 0"
```
