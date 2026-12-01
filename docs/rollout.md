# Plan a rollout across app catalogs

`concordance rollout` reads one or more catalog directories and reports what each requested platform has implemented and independently verified. An optional TOML file supplies packaging receipts, deployment receipts and cross-app prerequisites.

```sh
concordance rollout ../tawny/spec/tawny ../sepia/spec/sepia \
  --platform android --platform web --evidence examples/rollout/ports.toml
```

Each path points to a directory containing `catalog.toml`. Its final path component names the catalog in the report and evidence file. Use distinct directory names when comparing apps. Repeat `--platform` for each target. Add `--json` to get the same report as structured data. Omitting `--evidence` gives a catalog-only report.

## Run the examples

Run the command from the Concordance checkout that contains `rollout`. On the shared development Mac, Pressroom selects the build directory in the existing Concordance lane. This builds from the checkout and runs its command in one step.

```sh
devdisk status --need 1G
pressroom run --lane concordance --toolchain rust-1.99.1 --holder codex:concordance-rollout -- \
  cargo run --locked --bin concordance -- rollout \
  "$HOME/projects/tawny/spec/tawny" "$HOME/projects/sepia/spec/sepia" \
  --platform android --platform web --evidence examples/rollout/ports.toml
```

On another machine, run `cargo build --locked --bin concordance` and set `CONCORDANCE_BIN` to the resulting binary, for example `export CONCORDANCE_BIN="$PWD/target/debug/concordance"`. The Python 3 examples below use that path, or `concordance` on your path.

```sh
examples/rollout/run.py --apps-root /path/to/checkouts
examples/rollout/run.py --apps-root /path/to/checkouts --json
examples/rollout/run.py --demo
```

The first two commands read the Tawny and Sepia repositories under the supplied directory. The December 1, 2026 snapshot records four local packages and four staging deployments. The local receipts cover each app’s debug APK and static web ZIP. You can check those digests with `shasum -a 256 build/ports/*.apk build/ports/*.zip` in each checkout. Each staging Worker serves the web app and a separate staging APK. The deployment receipts identify the Worker release, the public download and its SHA-256. [Example evidence](../examples/rollout/ports.toml)

The demo creates two disposable catalogs. The blank catalog reports zero behaviors and asks for a baseline inventory. The second has one iOS behavior and zero Android or web records. Each target reports that behavior as uncovered. This gives a new port its first work item using the existing product catalog.

## Read a target

| Field | What it tells you |
| --- | --- |
| `baseline`, `baseline_records` | Which platform supplies the baseline, and how many behaviors have a record on it. |
| `platform_configured`, `recorded`, `uncovered` | Whether the catalog declares the requested target, how many behaviors have records there, and how many still need one. |
| `implemented`, `independently_verified` | How many target records claim implementation, and how many pass Concordance’s verification checks with their referenced evidence. |
| `behaviors` | Per-behavior status, verification, gaps, blockers, unresolved references and warnings. |
| `packaging`, `deployment` | The evidence file’s assertions about named artifacts and releases. A local package and a staging deployment have separate receipts. |
| `prerequisites` | A named provider and platform needed for one consumer behavior. `required_grant` names the provider’s permission, such as a namespace grant, an allowed web origin or a passkey site association. |

An empty evidence list means the file supplied no assertion for that category. A `pending` row identifies a specific check still needed. A `confirmed` row identifies the evidence its author supplied. Concordance validates the record structure and references. The operator who records a release checks the artifact and destination.

## Supply evidence

The file starts with `version = 1`. Repeat a table for each assertion.

| Table | Required fields |
| --- | --- |
| `[[packaging]]`, `[[deployment]]` | `catalog`, `target`, `artifact`, `release`, `status` |
| `[[prerequisites]]` | `catalog`, `target`, `behavior`, `provider_app`, `provider_platform`, `required_grant`, `status` |

Use `pending` or `confirmed` for `status`. Confirmed rows require an `evidence` array with at least one distinct nonblank reference. Pending rows can include existing evidence for a narrower check. Each consumer catalog in the file must be loaded, each evidence target must be configured in that catalog, and each prerequisite must name an existing behavior. The command validates the whole evidence file before selecting the requested platforms. A provider app can be identified by name without loading its catalog.

The example attaches three types of check to `library.join-library`.

| Join path | Provider | Result in this snapshot |
| --- | --- | --- |
| Browser contacts its Home | Colophon Home on the web | Confirmed for both staging origins. The Home returned each app’s exact origin through CORS. |
| Android app joins with a passkey | LUFF ID on the web | Pending for both Android packages. The staging Digital Asset Links file intentionally omits their shared signing certificate. |
| Android app or browser shows its signed request QR | Taupe on Android | Pending for all four consumer/platform pairs. The local 16-case check exercised the approval decision. Hosted admission still needs a completed camera scan and join. |

Tawny requests `reading.saved:write` and Sepia requests `reading.books:write`. Both Colophon grants include read access. The library owner reviews a single namespace in Taupe’s Android camera flow. The CORS checks authorize the browser origins to contact Home. A separate successful join establishes the member’s access to library data. [Example prerequisite records](../examples/rollout/ports.toml)

### Record a hosted check

Copy `examples/rollout/ports.toml` to a release-specific file. After verifying a deployed web release, update its `[[deployment]]` row with the release identifier, set `status = "confirmed"`, and add evidence pointing to the deployment receipt and smoke result for that origin and build. For Android, record the distribution destination, application ID, version code and verified package digest from the installed or distributed build. The `release` field can include the channel and exact build identifier.

Confirm a join prerequisite after a device completes that exact path. Record the Taupe Android build, the joining app’s platform and build, the requested namespace, the granted access and the observed result from a test library. A completed Tawny browser join confirms the Tawny web prerequisite for that provider. The other consumer/platform pairs retain their own evidence.

```sh
examples/rollout/run.py --apps-root /path/to/checkouts \
  --evidence /path/to/verified-release.toml --json
```
