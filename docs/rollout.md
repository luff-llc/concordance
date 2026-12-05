# Plan a rollout across catalogs and platforms

Run this example from the repository root. It reads two bundled catalogs and prints a report to standard output.

```sh
cargo run --locked --bin concordance -- rollout \
  examples/rollout/viewer examples/rollout/blank \
  --platform web --platform android --evidence examples/rollout/receipts.toml
```

In the viewer, the web behavior has implementation evidence. Independent verification is still open. The sample package has a receipt, and its deployment is pending. The Android target needs a behavior record and an approval from the example library on iOS. The blank catalog produces baseline inventory guidance. You can run `concordance inventory examples/rollout/blank --platform web` to start that inventory. [Sample receipts](../examples/rollout/receipts.toml)

## Use your catalogs

Pass the catalog directories and repeat `--platform` for each target. The last component of each directory path identifies the catalog, so give each catalog a distinct directory name. Add `--json` for machine-readable output. Omit `--evidence` for a catalog-only report. The command reads the catalogs in place.

| Report field | Meaning |
| --- | --- |
| `baseline_records` | Behaviors with a record on the configured baseline platform. |
| `recorded`, `uncovered` | Behaviors with a target record and behaviors that need their first one. An explicit `missing` status counts as recorded. |
| `implemented`, `independently_verified` | Implementation claims and the subset that meet Concordance's independent verification rules with resolvable evidence. |
| `behaviors` | Each behavior's status, gaps, blockers, unresolved evidence references and warnings. |
| `packaging`, `deployment` | Supplied receipts for each named artifact and release. Each stage has its own status. |
| `prerequisites` | The provider app, platform and permission required for a specific consumer behavior. |

## Supply rollout evidence

Start the TOML file with `version = 1`. A `[[packaging]]` or `[[deployment]]` record names the `catalog`, `target`, `artifact`, `release` and `status`. A `[[prerequisites]]` record names the `catalog`, `target`, `behavior`, `provider_app`, `provider_platform`, `required_grant` and `status`.

Set `status = "confirmed"` and supply a nonempty `evidence` list when a receipt exists for that stage or prerequisite. Use `pending` to track an outstanding check. An empty result list means no receipt was supplied for that category. A deployment receipt can identify a build and its destination. Verification of a particular user journey belongs to the behavior record.

Concordance validates the entire evidence file before filtering the selected targets. Load each referenced consumer catalog and declare each evidence target in that catalog. Prerequisites must name existing behavior IDs. The provider can be external to the set of catalogs. Evidence strings record supplied provenance and are not fetched by this command.
