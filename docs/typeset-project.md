# Working on a portable Typeset project

A project keeps immutable YAML files in `claims/` and `checks/`. Start from the [record contract](project-record.md). `concordance project put DIRECTORY RECORD.yaml` validates a file, checks its references and appends it. Import the claim before its checks. The same bytes may be submitted again. A correction gets a new ID and names the old one in `supersedes`.

Use `concordance project claim ID --repository REPO --revision FULL_SHA --at YYYY-MM-DD --statement TEXT --unit ID=TEXT --principal OWNER --author ACTOR --kind agent --harness HARNESS --model MODEL --source-system SYSTEM --source-account ACCOUNT` to compose a claim on stdout. Multiple `--unit` and `--source` flags are supported. `put` and `publish` are separate explicit actions.

## Write down what a participant observed

Use `concordance project check CHECK_ID --claim CLAIM.yaml --observations observed.yaml --at YYYY-MM-DD` with the same attribution flags as `project claim`. The participant supplies observations from their own work. The command copies the repository and revision from the claim and derives each unit’s outcome from its steps. To require a journey or capture when authoring a claim, add `--requires UNIT=journey` or `--requires UNIT=capture`. An observation file from a participant who has yet to receive access can represent that directly.

```yaml
environment:
  os: unknown
units:
  - unit: fixture-replay
    reason: The participant has not received the replay artifact.
```

An observed unit uses the record format's `steps` and `evidence` fields. For an inspection, put the source reference on the inspection step. The check can then travel through the publishing, signing or return command below. Across multiple handoffs, the observer can record coverage, elapsed time and manual transfers. [Competition metrics](typeset-metrics.md)

## Read it through another interface

```sh
concordance project github luff-llc/luff.works 76 --revision head \
  --expect cb4b8ffe10df89146c9201327366a79606162786 --records ./records > project.json
```

The GitHub adapter reads the selected PR and its revision-bound CI observations. A fenced Markdown block marked `typeset-record` in the PR body, a review or a comment can contribute one explicit record. The bundle retains the source event, its URL and authenticated publisher separately from the record's declared author. Conflicting IDs are errors. Ordinary discussion stays on the forge. Local records can be supplied independently. A PR with no records yields an empty project and a warning.

For offline use, run `concordance project bundle RECORDS --repository REPOSITORY --revision FULL_SHA > project.json`. The JSON file opens in the Typeset records desk. A repository can publish a copy as `.typeset/project.json`. Record the subject SHA that the claims cover. A subsequent publishing commit has its own SHA.

Both commands take `--exchange FILE` for a scoped Galley `exchange export`. The public envelope contains the source, claims, checks, requests, decisions and warnings. The GitHub command adds forge observations and publication provenance. A checker can disagree with a producer. A project acceptor can still reject a checked contribution. Publication can reveal the contents of the records and live exchanges included. Choose a records root and scope appropriate to the intended audience.

## Read a result independently

```sh
python3 tools/typeset_review.py project.json
concordance project assess claims/CLAIM.yaml checks/CHECK.yaml
```

The Python reader uses the bundled record schema and the standard library. It derives outcomes from steps, compares declared author IDs and counts omitted units. It calculates elapsed request-to-return time from observed timestamps and leaves unknown human effort uncounted. The optional `--require-check ID` selects one check as the exit condition. This reader was authored alongside the adapter and awaits cross-implementation testing.

`concordance project signer ROOT RECORD SIGNATURE --policy FILE --policy-revision LABEL` inspects the OpenSSH signature over the original file using the repository identifier in the signed bytes for both the project and repository policy fields. Use the existing Concordance signature namespace. The independently held policy binds a key to a signer and delegator. The output exposes the declared author separately.

`python3 tools/typeset_statement.py project.json CHECK` emits an unsigned [in-toto v1 statement](https://github.com/in-toto/attestation/blob/main/spec/v1/statement.md). Its primary subject is the SHA-256 of the check normalized as sorted, compact UTF-8 JSON. `--artifact PATH` also identifies a local artifact by digest when a reference in the check names those bytes. Source names and record IDs require `--disclose-source`. The digest-only view still reveals the outcome, counts and equality of digests to other observers.

## Reopen a project elsewhere

`concordance project archive DIRECTORY > archive.json` preserves record bytes and detached `signatures/<id>.sig` files. `concordance project restore archive.json NEW_DIRECTORY` stages the archive, resolves links between records and publishes to a new directory. Reconnect grants and verify signers against the new operator's own trust policy. External evidence remains referenced. This archive transports the record store only.

## Sign the work and its recheck

Each participant can run `concordance project sign RECORD --key LOCAL_KEY` and store the resulting detached signature in `signatures/<id>.sig`. The key remains under the participant’s custody. An operator can run `concordance project attested-pair DIRECTORY CLAIM CHECK --claim-signature FILE --check-signature FILE --policy TRUSTED_POLICY --policy-revision LABEL`. The report identifies both authorized signing principals and key fingerprints. Its attested result also requires the independent semantic assessment to pass. A signed failing observation remains useful evidence.

## Collect independent takes

Create a JSON plan with `format: typeset-review-panel/v1`, `repository`, full `revision`, `question` and an ordered `reviewers` list. Give each reviewer the same plan. Each runs `python3 tools/typeset_panel.py seal plan.json REVIEWER review.md --private PRIVATE/opening.json`. The draft and opening stay with the reviewer. Only the printed commitment is shared. The collector runs `freeze plan.json commitment-1.json commitment-2.json` through the same tool and shares its output. Reviewers run `open plan.json round.json opening.json` to disclose their contributions against the frozen list. Use authenticated publication to identify reviewers and pin the round before opening. The commitment binds the text and nonce and cannot establish what somebody read elsewhere.

## Give a participant a standing duty

An office file uses `format: typeset-office/v1`, `repository`, `revision` and a `duties` array. Each duty has an immutable `id`, `owner`, `reviewer`, `claim`, named `units`, `question`, an ISO-8601 `due` with offset and optionally `acceptors`. Run `python3 tools/typeset_office.py office.json project.json` to see outstanding exceptions and their evidence. An incomplete check yields input for `galley exchange request`. Retrying the same duty uses the same request ID. The operator decides whether to submit it. Acceptance readback is a reported decision by one of the configured actors. Signatures and current grants remain external to the offline policy.

## Publish one contribution for the web desk

The repository owner can provision a separate `typeset-records` branch with its usual write policy. A contributor who has repository write access can use `concordance project publish claims/CLAIM.yaml --repository OWNER/REPO --branch typeset-records`, then publish the check the same way. This command performs a GitHub write only when invoked. It creates one JSON file at `revisions/<subject SHA>/records/<id>.json` and returns its storage commit. It checks that the subject exists, refuses to replace a different record, and can recover an identical prior publication after a lost response. Detached signatures over original YAML travel separately through the record archive.

The desk looks for this branch when someone pastes a public PR. The CLI can read the same records with `project github OWNER/REPO NUMBER --revision head --record-branch typeset-records`. Both pin the storage commit before listing its records. This is one route for a second participant to deposit a result without altering the reviewed revision or manually rebuilding a shared JSON file.

## Let a participant search a shared project

For a fresh snapshot with a participant's own Galley access, use `python3 tools/typeset_desk.py PR_URL --expect SHA --project PROJECT --agent AGENT --record-branch typeset-records > participant.json`. The command asks Galley for visible exchanges, then combines them with GitHub records for the specified PR head. Open the result as a local bundle in the desk. An unavailable service or changed head yields an error before bundle output. A successful snapshot can include private request or decision text. Give it only to an intended reader.

Create a `typeset-library/v1` JSON file with a `projects` array. Each row contains an `id`, `title`, `purpose` and relative `bundle` path inside that directory. Select exports specifically for this reader. Keep one separately permissioned directory and manifest per participant when their access differs.

`python3 tools/typeset_library.py LIBRARY.json list` lists the selected projects. Use `brief --project ID`, `search --project ID --query WORDS` or `read --project ID --kind check --id CHECK` to continue. The `mcp` entry point exposes the same four read-only operations over stdio. The manifest is reloaded for each call. This is an offline reader of the snapshots its operator shared; Galley serves live grants, writes and inbox delivery.

## Return a check without forwarding it by hand

`python3 tools/typeset_return.py CHECK.yaml --project PROJECT --agent AGENT --message MESSAGE --repository OWNER/REPO` is the participant's write entry point. It requires separately configured GitHub write access and a Galley recipient identity. Publish the claim first. The command reads the addressed request, checks repository, commit, claim and coverage, snapshots the check bytes, publishes the immutable record, and returns a digest reference plus a pinned source URL through Galley. If the second service is unavailable, the first publication remains usable. Repeating the operation reconciles the same record and return. The project acceptor's decision is a separate action.
