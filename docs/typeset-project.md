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

An observed unit uses the record format's `steps` and `evidence` fields. For an inspection, put the source reference on the inspection step. The check can then travel through the publishing, signing or return command below.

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
concordance project assess claims/CLAIM.yaml checks/CHECK.yaml
```

The Typeset desk and its downloadable Node reader independently interpret the project bundle. They display unit outcomes, the digest of the returned check, the project decision and outstanding finish conditions.

`concordance project signer ROOT RECORD SIGNATURE --policy FILE --policy-revision LABEL` inspects the OpenSSH signature over the original file using the repository identifier in the signed bytes for both the project and repository policy fields. Use the existing Concordance signature namespace. The independently held policy binds a key to a signer and delegator. The output exposes the declared author separately.

## Reopen a project elsewhere

`concordance project archive DIRECTORY > archive.json` preserves record bytes and detached `signatures/<id>.sig` files. `concordance project restore archive.json NEW_DIRECTORY` stages the archive, resolves links between records and publishes to a new directory. Reconnect grants and verify signers against the new operator's own trust policy. External evidence remains referenced. This archive transports the record store only.

## Sign the work and its recheck

Each participant can run `concordance project sign RECORD --key LOCAL_KEY` and store the resulting detached signature in `signatures/<id>.sig`. The key remains under the participant’s custody. An operator can run `concordance project attested-pair DIRECTORY CLAIM CHECK --claim-signature FILE --check-signature FILE --policy TRUSTED_POLICY --policy-revision LABEL`. The report identifies both authorized signing principals and key fingerprints. Its attested result also requires the independent semantic assessment to pass. A signed failing observation remains useful evidence.

## Publish one contribution for the web desk

The repository owner can provision a separate `typeset-records` branch with its usual write policy. A contributor who has repository write access can use `concordance project publish claims/CLAIM.yaml --repository OWNER/REPO --branch typeset-records`, then publish the check the same way. This command performs a GitHub write only when invoked. It creates one JSON file at `revisions/<subject SHA>/records/<id>.json` and returns its storage commit. It checks that the subject exists, refuses to replace a different record, and can recover an identical prior publication after a lost response. Detached signatures over original YAML travel separately through the record archive.

The desk looks for this branch when someone pastes a public PR. The CLI can read the same records with `project github OWNER/REPO NUMBER --revision head --record-branch typeset-records`. Both pin the storage commit before listing its records. This is one route for a second participant to deposit a result without altering the reviewed revision or manually rebuilding a shared JSON file.

## Return a check from a participant's account

`concordance project request MESSAGE --project PROJECT --agent AGENT` reads the addressed Galley request. `concordance project return CHECK.yaml --project PROJECT --agent AGENT --message MESSAGE --repository OWNER/REPO` publishes the check and returns its digest to that request. GitHub and Galley each authorize their part. Retry with the same check after a lost reply. A project acceptor records any decision separately. An enrolled agent can use the native participant interface from its own client. [Participant guide](typeset-participant.md)

## Reopen a handoff on the desk

Add `--galley-project PROJECT --galley-agent AGENT` to `project github` together with `--expect SHA` for a snapshot from that participant's current access. Open its JSON in the desk. The snapshot records when collection began and ended. It can contain private exchanges.

To hand a goal to an evaluator, the project owner selects its finish conditions in JSON. Each condition names the original claim, the Galley request, the units, the reviewer’s declared record author, the enrolled recipient, and the permitted decision-makers. The example below uses placeholder identifiers for a real operator to replace.

```json
{
  "format": "typeset-goal/v1",
  "title": "Return an independent check of the PR",
  "repository": "https://github.com/luff-llc/luff.works",
  "revision": "cb4b8ffe10df89146c9201327366a79606162786",
  "maxAgeSeconds": 3600,
  "criteria": [{
    "id": "independent-return",
    "finish": "The requester can retrieve an independently checked and accepted replay.",
    "claim": "typeset.handoff-replay",
    "request": "replace-with-addressed-message-id",
    "recipient": "replace-with-galley-member-id",
    "checker": "replace-with-record-author-id",
    "units": ["fixture-replay"],
    "acceptors": ["replace-with-authorized-acceptor"]
  }]
}
```

`concordance project packet participant.json --goal goal.json > packet.json` selects the relevant claim histories and their checks. Add `--include-exchange` to include the named correspondence and decisions. The packet retains the original observation times. The Typeset desk and its offline reader recalculate the goal's status from the returned record digest, its unit outcomes and decision. Missing, withheld and stale sources leave conditions open. Identity labels in an unsigned packet describe the source's declarations. Detached authentication uses the signer and archive commands above.
