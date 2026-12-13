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
in Concordance speaks newline-delimited JSON-RPC over stdio. Each MCP step starts
a server, initializes it, and calls the declared tool. This command exercises the CLI and the SDK server in separate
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

## Naming the executables in catalog.toml

A catalog can name the executables that serve its controls, so `chain run` needs
no flags:

```toml
[controls]
cli = "target/release/justify"   # relative to the repository root
# cli_args = ["--as", "reader"]
# mcp = "target/release/justify"
# mcp_args = ["mcp"]
```

A path with a slash is relative to the catalog's repository (the nearest
ancestor holding `.git`, else the catalog directory) and must exist; a bare name
is found on `PATH`. `--cli` or `--mcp` replaces the executable and, with it, the
catalog's arguments; `--cli-arg` or `--mcp-arg` alone replaces only the arguments.

## Initial state and steps

Each chain and transport gets a fresh working directory outside the source tree.
It starts empty unless `given.fixture` copies in a directory relative to the
chain file or `given.git` initializes Git. Steps in that run share the working
directory. A fixture can reach a sibling through `..` within the
Git worktree. For a catalog outside Git, the catalog directory is the boundary.
Use synthetic fixtures containing ordinary files and directories. Fixture copies
reject symlinks and Git metadata. `given.git.date` initializes a main branch and
commits the fixture with fixed author, committer and timestamps. `given.clock`
supplies the UTC calendar date used by date-sensitive Concordance commands.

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
      expect: {exit: 0, json: {"$.releases[0].id": release.preview}}
    - run: [track, ., --format, json]
      expect: {json: {"$.releases[id={release}].id": release.preview}}
```

A `run` step invokes this Concordance binary with literal argv. A `do` step
selects a catalog entry with a control and supplies its fields in `with`.
The CLI uses the control's argv and optional JSON stdin. MCP uses its tool name
and argument object. Executable paths and fixed startup arguments come from the
caller or from `[controls]` in catalog.toml. Use absolute paths for script arguments passed to an interpreter because
the working directory is the fixture. Treat catalogs you execute as code.

An `edit` step changes one regular file in the working directory between other
steps, for example to tamper with a record and prove the next step refuses it:

```yaml
- edit: {file: shop.json, replace: '"text":"set it"', with: '"text":"set It"'}
- edit: {file: notes.txt, content: "written by the chain"}
```

`replace` must occur exactly once in the file; `content` writes the whole file
(its directory must exist). The path stays inside the working directory and is
never followed through a link. All fields accept `{name}` captures. An edit step
takes no `with` or `keep` and expects only `files`, `unchanged` or
`remains_absent`.

CLI results are parsed as JSON when possible. Other results are text with final
newlines removed. For `track --format json`, the result is the generated JSON
document. MCP uses structured content when supplied, including the scalar
`result` wrapper used by FastMCP, or the text from a single text block.
`keep` publishes captured values after every assertion in the step passes. A
step may reference names captured by earlier steps in the same chain and
transport. A whole `{name}` preserves its JSON type. Embedded references and
literal argv resolve to text.

Paths start with `$` and accept object keys (`.key`), zero-based array indices
(`[0]`) and selectors (`[key=value]`). A selector must match exactly one array
element. `[id=1]` selects a number and `[id="1"]` selects a string. Other bare
words such as `[platform=ios]` select strings. Quote a string using JSON syntax
when it contains a closing bracket or spells a JSON literal. In `[id={saved}]`,
the captured value is compared directly, so punctuation in it is ordinary data.
A missing path fails even when the expected value is null.

| Expectation | Observation |
| --- | --- |
| `exit` | Exact process exit code for a CLI invocation |
| `ok`, `refused` | Success, or an application refusal from a control (see Refusals) |
| `result` | Exact JSON value or text |
| `json` | Map of result paths to expected values |
| `files` | Map of relative paths to `exists`, `contains`, and/or `json` checks |
| `unchanged` | Files that exist before and after the step with identical bytes |
| `remains_absent` | Paths that must be absent both before and after the step |
| `stdout`, `stderr` | `contains` and/or `not_contains` for plain CLI output |
| `result_file` | Compare a JSON result to a fixture's .json file, or raw stdout to a text golden |

### Refusals

A control can declare `refusal: {exit: [3], mcp: {code: refused}}`. A CLI
refusal must exit with a declared code. An MCP refusal must return
`isError: true` and a `structuredContent` object containing every declared
marker field with its exact JSON value. Additional fields are allowed. A control
used with a refusal assertion must declare its marker for each binding it offers.
Use an exact `exit` expectation for a literal command.

An undeclared CLI failure or generic MCP tool exception fails the step,
including a step expecting `ok: false` or `refused: false`. An exact CLI
exit expectation can check a known failed command. A JSON-RPC error or invalid
reply is an invocation error.

### Execution limits and reports

Each step has a 30-second deadline. Set `timeout: 5` on a chain to give each
step five seconds, or on an individual step to override its chain. The allowed
range is 1–3600 seconds. MCP initialization and the tool call share the step's
deadline. Each step captures up to 1 MiB each of standard output
and standard error. Going over either limit fails the invocation. The runner
starts each tool in its own process group. On macOS and Linux, cleanup also
finds descendants by following parent-child links. A helper that leaves the
group and is reparented before that walk can survive. This can happen when a
CLI tool exits or an MCP helper double-forks. Nested runs have a maximum depth
of four.

Each step gets a fresh private `HOME` alongside the temporary working directory.
Cleanup signals the group and any discovered descendants, reaps the step's
process, then waits up to 200 ms for the signalled group and processes to
disappear before removing `HOME`. This also runs after a failed step or
timeout. On Unix systems where observing an exit also reaps the leader, the
runner can no longer safely signal its group. A group member can survive a
normal CLI exit on those systems.

If `TMPDIR` names a directory that does not exist, the runner uses `/tmp`
when it is outside the source tree.
After the last step it removes the working directory, including read-only
subdirectories. Cleanup leaves symlink targets alone. On Unix systems where
the runner cannot safely reopen or chmod an inaccessible directory, a cleanup
error makes the run fail.

Child processes get `LC_ALL=C`, `TZ=UTC` and a path containing the system
directories and the selected tool and interpreter directories. If the system
path lacks Git, the runner also includes the directory of the Git executable
it found. A Python script invoked through `uv run` can use the selected
virtual environment's interpreter. A given clock
also sets log timestamps to midnight UTC. Explicit command dates take precedence.

The report identifies each step by its number and its control ID, `run` or `edit`.
Argument values, standard input and full child results stay private. Failed
comparisons report types, exit codes or lengths. Diagnostics mask environment
values of at least eight bytes when the variable name contains a credential
word such as `TOKEN` or `PASSWORD` as a whole identifier component. The
agent socket path in `SSH_AUTH_SOCK` is exempt. Diagnostics also remove
credentials from URLs. MCP standard error is captured privately.

Steps expect success by default. Failed assertions stop the current chain.
Other selected chains and transports continue. Exit 0 means every step passed,
1 means an assertion failed, and 2 means a definition, setup or invocation
failed. An invocation error appears in its step report. Repeat `--chain` to
select several IDs.

## Testing the runner with chains

`tests/interaction_chains.rs` runs the acceptance catalog. A second Rust test
invokes `fixture.fail` and `crash.crashed` separately and checks each process
exit code and JSON report. Both must exit 1 with `steps[0].passed == false`.

The suite's `catalog.toml` includes `runner.yaml` alongside the direct children
of `chains/`. The runner journeys check listing, passing and failing steps,
skipped steps, validation, capture and selector semantics, the chain clock, and
refusals on both transports. The MCP crash fixture speaks newline-delimited
JSON-RPC in plain Python. The same client sees a marked refusal pass and a tool
exception fail. The record journey checks full and partial scope, compares the
recorded CLI, MCP and fixture digests with SHA-256 computed from the input files,
and checks that private arguments and remote credentials stay out of the evidence.
It changes an ignored file during a run and verifies that publication is refused.
Other journeys check deadlines, output limits and the child environment. The
Rust boundary test starts `depth.one` with its child at depth four and then
five. The redaction test runs `record.redaction` with synthetic environment
values and checks the reported chain ID and exit-code diagnostic.

## Run evidence

`--record FILE --by MEMBER` writes a version 1 project check. `--by` (required)
is the author id, `--by-kind` is `agent` (default), `human` or `automation`,
`--principal` defaults to `--by`, and `--model`, `--harness` and `--account`
default to `unknown`. Each chain and transport has a unit with a journey step per
declared step and the SHA-256 of the chain file as evidence.

The record identifies the commit and compares the Git index, worktree, named
executables, fixed arguments and fixture inputs before and after the run. A
difference prevents publication. The worktree digest includes ignored files.
The `chain_run` mapping lists the catalog, selectors, requested transports,
executed combinations and omitted chains. An unfiltered run covering all
applicable transports uses the `interaction-chains` claim. A subset uses
`interaction-chains.partial`. Records are unsigned. See the
[record fields](format.md#interaction-chains) and
[project record tools](project-record.md).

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

The mutation command uses the calling Concordance binary as its judge by
default. `--judge EXE` selects a trusted build explicitly. The judge runs each
literal `run` step with the subject binary and checks its exit status and result.

On 12 December 2026 the Rust judge ran against a scratch copy of `b703e7e`
with this single change to `check` in `src/chains/runner.rs`.

```diff
-    if actual != Some(want) {
+    if false && actual != Some(want) {
```

To repeat the check, set `mutant` to a scratch checkout of that commit, apply
the diff above there, and set `judge_target` to an empty build directory in
the Concordance lane. The separate target binds the tests to the mutant's
fixtures and binary.

```sh
DISABLE_AUTH=1 pressroom run --lane concordance --toolchain rust-1.99.1 --holder codex-chains-fix -- \
  cargo test --manifest-path "$mutant/Cargo.toml" --target-dir "$judge_target" --test interaction_chains
```

Cargo exited 101. The mutant passed its own catalog. Both the independent
failure check and the depth boundary test caught its incorrect exit status.

```text
test outside_judge_requires_failed_steps ... FAILED
test concordance_journeys_pass ... ok

assertion `left == right` failed: fixture.fail must exit 1
  left: Some(0)
 right: Some(1)

test result: FAILED. 2 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 15.83s
```

The judge proof was repeated from the review-fix worktree with `DISABLE_AUTH=1`.
The calling binary judged both subjects. It first required `runner.fail` to
pass on the baseline, then rebuilt the subject with the same single edit.

```sh
DISABLE_AUTH=1 pressroom run --lane concordance --toolchain rust-1.99.1 --holder codex-chains-fix -- \
  cargo run --locked --bin concordance -- chain mutate tests/chains --chain runner.fail \
  --replace 'src/chains/runner.rs:if actual != Some(want):if false && actual != Some(want)'
```

The clean judge caught the fault at step 1. The command exited 0:

```text
step 1: "exit: expected 1, actual 0"
caught
```
