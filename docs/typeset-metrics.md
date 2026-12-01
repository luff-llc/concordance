# Measuring human work across Typeset runs

Use the same logical tasks, pinned repository revision and trial protocol in each run. The protocol should identify the task instructions, founder role, stopping rule, and observation method. Give every run its own run ID, bundle export and evidence directory. The metrics tool reads bundles through the existing Typeset review reader. It keeps evidence and reports on the local machine.

## Declare a trial

Save a manifest such as the following alongside the exported bundle. Each key in `requests` identifies a logical task across trials. Its value identifies that run's addressed request in the bundle. The example names and evidence links are placeholders.

```json
{
  "format": "typeset-metrics-run/v1",
  "run": "baseline-01",
  "protocol": "devin-handoffs-v1",
  "bundle": "baseline-bundle.json",
  "log": "baseline-evidence",
  "window": {
    "start": "2026-12-01T10:00:00Z",
    "end": "2026-12-01T12:00:00Z"
  },
  "followUpMs": 3600000,
  "requests": {"handoff-review": "request-17"},
  "sources": ["urn:galley:order:trial-baseline-01"],
  "coverage": {
    "manual-transfer": {"status": "partial", "sources": ["urn:galley:message:observer-notes"]},
    "founder-intervention": {"status": "unknown"}
  }
}
```

The observation window includes the start and excludes the end. Dates need a timezone. Integer times are Unix milliseconds. A fixed `followUpMs` gives each request the same observation period starting at its recorded creation. The whole period must fit in the declared window. Omit the field to observe requests through the common end of the trial.

## Record interventions

```sh
python3 tools/typeset_metrics.py init baseline.json
python3 tools/typeset_metrics.py record baseline.json \
  --id handoff-17-copy --request request-17 --at 2026-12-01T10:25:00Z \
  --kind manual-transfer --kind founder-intervention \
  --source urn:galley:message:handoff-17-copy
```

A manual transfer is a person carrying information or an artifact between participants. A founder intervention is an action by the founder to move the request forward. When the same action qualifies for both measures, record one ID and both kinds. Each kind then counts the action once. More evidence links can be supplied by repeating `--source`. Use a timestamp from the observation and a stable ID tied to that action. Retrying the same record is safe. A different payload under the same ID produces a conflict.

Finalize each kind's coverage in the manifest after observation. Use `complete` and link the observer record that accounts for the named requests across their full observation periods. A complete declaration and an empty initialized log yield an observed zero. With `partial` or `unknown`, listed events establish a lower bound. The total and rate remain unknown. Keep the manifest, bundle, and evidence directory together when sharing a trial. The log binds the run ID, revision, protocol, requests, window and follow-up period.

## Report and compare

```sh
python3 tools/typeset_metrics.py report baseline.json candidate.json \
  --compare baseline-01 candidate-01
```

Each run reports linked sources, observed events per request, cohort totals and rates, and request-to-return durations derived from the bundle timestamps. The time denominator is the number of timed returns. Pending, unavailable, late and undated requests retain their own status. A bundle collected midway through a trial only supports the returns actually visible in that snapshot.

Deltas are candidate minus baseline. Each human metric needs complete coverage on both sides. Elapsed-time comparisons need a timed return from every matched task. A comparison requires the same protocol, repository, revision, logical task set and observed exposure. With fixed follow-up, request creation times may differ between runs. Without it, observation durations and each task's offset from the start must match. The report gives a reason for every withheld comparison. The named observer supplies the coverage declaration. The tool neither authenticates the observer nor infers that a missing entry proves zero effort.
