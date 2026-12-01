# Return a check as an enrolled participant

The contributor who receives a Galley request runs `concordance project participant` on a machine with their own Galley project enrollment. The native Concordance command uses the installed `galley` CLI for the addressed exchange and authenticated `gh` for the original PR and its evidence branch. The project must already have published the claim there. The return uses the repository write access of the local GitHub identity.

Save a binding as `participant.json`. Replace the illustrative selectors, PR head and declared author with the actual project values. The Galley actor identifies the recipient. Concordance's attribution describes who observed the check and through which source account it is being contributed.

```json
{
  "format": "typeset-participant/v1",
  "project": "project:widget",
  "agent": "widget-reviewer",
  "actor": "agent:widget-reviewer",
  "repository": "example/widget",
  "pull": 42,
  "revision": "0123456789abcdef0123456789abcdef01234567",
  "recordBranch": "typeset-records",
  "attribution": {
    "principal": "example-maintainer",
    "author": { "kind": "agent", "id": "widget-reviewer" },
    "harness": "reviewer-client",
    "model": "unknown",
    "source": { "system": "github", "account": "widget-review-bot" }
  }
}
```

Read a page of the inbox, then substitute its message ID. If `complete` is false, pass `--after` with the returned `next` cursor. A page may contain zero requests for this particular revision while later pages remain.

```sh
concordance project participant --binding participant.json inbox
concordance project participant --binding participant.json show MESSAGE_ID
```

`show` reports the original claim, any missing units and the storage commit read from the evidence branch. Collect the observations for the requested units and save them in the native `project check` input format. For example, this file explicitly leaves one unit unrun.

```yaml
environment:
  os: Linux
units:
  - unit: linux-package
    reason: The packaging fixture was unavailable to this runner.
```

Preview the record, destination and digest. To return it, supply the same check ID, observation date, input and optional `--supersedes`, plus the exact preview digest. The explicit return publishes to the configured evidence branch, then attaches the content reference to the Galley request. Retrying the same return reconciles a publication that succeeded before delivery of the reply.

```sh
concordance project participant --binding participant.json draft MESSAGE_ID \
  --id widget.review-1 --at 2026-12-01 --observations observations.yaml
concordance project participant --binding participant.json return MESSAGE_ID \
  --id widget.review-1 --at 2026-12-01 --observations observations.yaml --expect DIGEST
```

## Connect an agent client

The enrolled contributor can register the same binary as a stdio MCP server in their agent client. Use an absolute executable path if the client has a different PATH.

```json
{
  "mcpServers": {
    "widget-review": {
      "command": "concordance",
      "args": ["project", "participant", "--binding", "/absolute/path/to/participant.json", "mcp"]
    }
  }
}
```

`participant_inbox` accepts the optional cursor `after`. `participant_request` takes `message`. `participant_draft` takes `message`, `checkId`, `date` and an inline `observations` object, with optional `supersedes`. `participant_return` takes the same arguments plus `expectedDigest`. All destinations and identity selectors come from the local binding. The project acceptor makes the subsequent decision in Galley.
