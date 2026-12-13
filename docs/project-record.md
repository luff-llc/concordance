# Project records: claims and checks

A project record states something about a repository at one exact commit, in a form any
tool or agent can write and any other can check. There are two kinds:

- A **claim**: what its author says holds at a commit, split into named units.
- A **check**: what someone ran against a claim, unit by unit, and what they observed.

Records do not replace catalogs. A catalog says what a product should do on each
platform; a catalog `verification` records an independent review of one platform record.
Claims and checks cover statements that are not catalog entries (a release's checks pass,
a fix holds), and a check cites existing receipts (catalog verifications, tracker facts,
UI reviews, logs, URLs) by reference instead of copying them. Catalogs without records,
and records without catalogs, are unaffected by each other.

The schema is [`schema/project-record.schema.json`](../schema/project-record.schema.json);
the Rust API is `concordance::project_record` (`parse`, `load`, `assess`, `RecordSet`).
Examples are in [`examples/records`](../examples/records).

## Files

A project picks a records directory. Claims live in `claims/`, checks in `checks/`, one
UTF-8 YAML file per record, named `<id>.yaml`:

```text
records/
  claims/widget.release-checks-pass.yaml
  checks/widget.release-checks-pass.checker-2026-12-01.yaml
```

An ID is one or more dot-separated segments of lowercase letters, digits and hyphens,
each starting with a letter or digit. IDs are unique across both directories and
immutable: a record is never edited after it is published. A correction is a new record
whose `supersedes` names the one it corrects. `RecordSet::load` rejects a file whose name
is not its ID, a record in the other kind's directory, a duplicate ID, a check whose claim
is absent, a `supersedes` that names no record of the same kind or forms a loop, and a
`claims` or `checks` that is not a directory or cannot be read (only an absent one is
skipped). The root itself must be a directory, and a `claims` or `checks` link must resolve to one.
Every other entry except dotfiles (any name whose first byte is `.`) must be a `.yaml` record. Each
listed entry must be named `<id>.yaml` and hold its directory's kind; the file a link
resolves to must too, wherever it lives, including through a linked `claims` or `checks`
directory. File and directory names are checked as their directories list them, so on a
case-insensitive filesystem a path typed in another case gives the same result. A record
whose `claims`, `checks` or file name cannot be read that way, because its directory
cannot be listed, is rejected rather than checked against the name as typed. A record
set finds its `claims` and `checks` directories by looking those names up in the root, so
on a case-insensitive filesystem a directory stored as `Checks` is read as the set's checks;
loading one file judges only the names along its own path.

Both kinds carry `record` (`claim` or `check`), `version: 1` (any integral number, as
JSON Schema counts `1.0`; the same goes for exit codes), `repository` (where the
commit lives) and `commit`: a full lowercase 40-character SHA-1 or 64-character SHA-256.
An abbreviated commit is rejected, as it is in a catalog verification (see
[format](format.md)).

Records are written in a YAML subset that every YAML schema types the same way, so the
published schema reads them as `concordance::project_record` does. A record uses no
anchors (`&a`), aliases (`*a`) or tags (`!!int`, `!!str`, `!x`, `!`), and writes every
integer in plain decimal: `0`, `42`, `-1`, never `01`, `+1`, `0x1F`, `0o17` or `0b1`. A
record that breaks either rule is rejected, naming the line. Quote text that looks like a
number, including a commit made only of decimal digits.

## Claim

```yaml
record: claim
version: 1
id: widget.release-checks-pass
repository: https://git.example.org/example/widget
commit: 34ef75b242c7a9c3d156b9cabed43b83eadc783e
at: 2026-12-01
statement: Every release check of the widget project passes at 34ef75b….
attribution: { … }           # see Attribution
units:
  - id: unit-tests
    statement: "`cargo test --locked` exits 0."
  - id: settings-screen
    statement: The settings screen renders its empty state.
    requires: [capture]      # as verify_requires in catalogs
sources:                     # where the claim was made (evidence references)
  - kind: url
    ref: https://git.example.org/example/widget/pulls/42
```

Units are what a check can reach separately; their IDs are slugs, unique in the claim.
`requires` names evidence a passing check must include: `capture` needs a passed capture
step, `journey` a passed journey step.

## Check

```yaml
record: check
version: 1
id: widget.release-checks-pass.checker-2026-12-01
claim: widget.release-checks-pass
repository: https://git.example.org/example/widget   # must equal the claim's
commit: 34ef75b242c7a9c3d156b9cabed43b83eadc783e       # must equal the claim's
at: 2026-12-01
attribution: { … }
environment:
  os: macOS 15
  arch: arm64
  runner: local
  clean_worktree: true
  tools: { cargo: 1.99.1 }
units:
  - unit: unit-tests
    outcome: passed
    steps:
      - method: command
        argv: [cargo, test, --locked]
        exit_code: 0
        outcome: passed
    evidence:
      - kind: file
        ref: logs/cargo-test.txt
        sha256: 9143a62f…
  - unit: linux-packaging
    outcome: not-run
    reason: The checker had no Linux machine.
```

`environment` describes where the check ran; a unit or step may override it.

Checks written by `chain run --record` include an optional `chain_run` mapping.
It identifies the selected and omitted chains, transports, and input digests for
that run. See [interaction-chain record fields](format.md#interaction-chains).

### Steps

Each step has a `method` and an `outcome` (`passed`, `failed` or `not-run`):

| Method | Names | Notes |
| --- | --- | --- |
| `command` | `argv`, the exact argument vector, program first | |
| `journey` | `journey`, a test reference in catalog form (`path#Suite.method`); both the path and the test name are required | `argv` optional: how it was run |
| `capture` | `capture`, a capture key (`screen.state`) or capture file | |
| `inspection` | evidence of what was inspected | |

A step with `argv` that ran records its observed `exit_code`. It passed exactly when the
exit code equals `expected_exit_code` (default 0), so a step that checks a rejection
records `expected_exit_code: 1`. Both are signed 64-bit integers, and the schema states
that range. A step with no `argv` has no exit code. A `not-run` step
has no exit code and says why in `reason`; only `not-run` steps have a `reason`. Use `notes` for remarks on work that ran.

### Outcomes

Outcomes are derived bottom-up, and each stored outcome must equal its derivation:

- A unit is `failed` if any step failed, `passed` if every step passed, `not-run` if no
  step ran (or it has no steps), and `partial` otherwise (some passed, the rest did not
  run).
- A `not-run` unit without steps says why in `reason`; only a `not-run` unit has a
  `reason`. A unit that ran cites at least
  one evidence reference, on the unit or on a step.
- The check's outcome is not stored. It combines the outcome of every claim unit the same
  way; a unit the check does not mention counts as `not-run`.

A check is **independent** when its author's `id` differs from the claim author's,
ignoring case and surrounding record whitespace, and neither is `unknown`: the rule
catalog verifications use for `by` and `implemented_by`. A check is **observed** unless it
says `basis: reported`, meaning its results are imported from another system's report
(a CI run's status, say) rather than seen by the checker; a reported result is not an
observation. A check **verifies** its claim when it is independent, observed and its
outcome is `passed`, so a reported check keeps its checker's identity and outcomes but
never verifies. `assess` validates both records again first, so
an edited value whose stored outcome no longer matches its steps is rejected. Like catalog `verified`, neither is ever stored.

## Attribution

```yaml
attribution:
  principal: example-maintainer   # who the work is for and accountable to
  author:
    kind: agent                   # human, agent or automation
    id: checker-agent             # compared for independence
  harness: other-harness          # required for agent and automation authors
  model: unknown                  # likewise; "unknown" is explicit and permitted
  delegator: example-coordinator  # who handed the work over, if not the principal
  source:
    system: example-forge         # where the record was produced or published
    account: checker-bot          # the account it was published under, or "unknown"
```

`at` must be a real calendar date (`2025-02-29` is rejected). No identity field may be blank; write `unknown` instead. Every text field (statements,
reasons, evidence references, capture and journey references) needs a non-whitespace
character, where whitespace is Unicode `White_Space` plus U+FEFF; a url reference may
contain none of it (percent-encode it instead) (the schema pattern
`[^\s\u0085\uFEFF]` gives the same set in ECMAScript). A capture key or journey reference needs an ASCII letter or digit, as catalog
evidence does, and a journey's path and test name each need a visible letter or digit (any
script), so an invisible character such as U+200B names nothing. The test name is the last
dot-separated part after `#`, so `path#Suite.` names no test. A command's program name
(`argv[0]`) and each `environment.tools` name also need a non-whitespace character; later
arguments are kept verbatim, but no argument may contain NUL, since such a command cannot
be started. A delegator that names the
author is rejected; omit it when nobody else handed the work
over. Human authors may omit `harness` and `model`.

## Evidence references

Records reference receipts that already exist and never embed them:

| Kind | `ref` | Extra fields |
| --- | --- | --- |
| `url` | a URL with a scheme; `http(s)` also needs a valid host | |
| `file` | a path, optionally anchored (`path#Symbol`, `path:L10-L20`) | |
| `catalog-verification` | the catalog directory | `entry` (stable ID), `platform` |
| `tracker-fact` | the tracker directory | `event` (event ID in `log.jsonl`) |
| `ui-review` | the review file | |

Any reference may carry `sha256`, the digest of the referenced bytes when they are fixed,
and a `note`.

## Validating

```sh
cargo run --locked --example validate_record -- examples/records/claim.yaml examples/records/check.yaml
```

prints each record and, for each check, its derived outcome per unit, whether it is
independent and whether it verifies its claim. Every check's claim must be among the files
given. A duplicate key in a file, or a record ID given twice, is an error. Any problem prints
`error:` lines and exits 1;
`examples/records/check-short-sha.yaml`, whose commit is abbreviated, is rejected.
