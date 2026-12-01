# Return a project check to its requester

A reviewer needs their own saved Galley project binding, the addressed request ID, and GitHub access to the selected evidence branch. The requester can share a PR URL, full head commit and message ID. Grant approval and project decisions stay with the participants authorized to make them.

```sh
concordance project request "$MESSAGE" --project "$PROJECT" --agent "$REVIEWER"
concordance project github "$REPO" "$PR" --revision head --expect "$HEAD_SHA" \
  --record-branch typeset-records --galley-project "$PROJECT" --galley-agent "$REVIEWER" > project.json
```

The first command checks that the saved inbox actor is the recipient. A fresh snapshot combines the pinned GitHub records and the selected participant's visible Galley requests and decisions. Its `collection.startedAt` and `finishedAt` are UTC timestamps. The corresponding `startedAtMs` and `finishedAtMs` are Unix milliseconds. Collection spans sequential reads of two services. Another participant may see a different subset of Galley messages.

After recording observations for each requested unit, including anything that did not run, return the resulting version-one check file.

```sh
concordance project return "$CHECK_FILE" --message "$MESSAGE" \
  --repository "$REPO" --branch typeset-records --project "$PROJECT" --agent "$REVIEWER"
```

Concordance reuses the selected check object for its GitHub publication and its contribution digest. The existing evidence branch must contain the matching claim. The Galley response records the check ID, its content URN and an immutable GitHub URL. Galley compares the request version before accepting a return. If a reply is lost, run the same command with the same participant and check. A previous return is confirmed against both Galley and the evidence branch. A conflicting return or check is surfaced to the reviewer.
