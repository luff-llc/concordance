# Propose catalog edits together

A proposal collects platform-record edits for one catalog. Run this from the repository root to preview the bundled Android and web changes.

```sh
cargo run --locked --bin concordance -- propose \
  examples/rollout/viewer examples/proposals/android-web.toml > proposal.patch
cat proposal.patch
```

The patch adds the first Android record and adds a note to the existing web record. Concordance builds the complete candidate in memory and validates it once. The validation summary goes to standard error. Standard output contains one unified diff spanning all changed areas, or is empty when the catalog already matches the proposal. An invalid proposal exits unsuccessfully with diagnostics and produces no patch. The preview leaves catalog files as they were.

After reviewing the patch, apply those exact hunks from the repository root:

```sh
git apply --directory=examples/rollout/viewer proposal.patch
```

Patch paths start at the catalog directory. Substitute the catalog's repository-relative path for `examples/rollout/viewer`, or omit `--directory` if the catalog is at the repository root. Apply in the same working tree you previewed. Git checks the hunk context during application. If the catalog, its evidence, or independent reviews have changed since preview, regenerate the patch and review it again.

## Write a proposal

Use `version = 1` and one `[[edit]]` per change. An edit identifies the `target` (entry ID, `entry#detail`, or `entry@surface`) and `platform`. Changes to the same entry run in file order. Supply a `status` to create a local record. Parent entry records must exist before adding their surface records.

```toml
version = 1

[[edit]]
target = "document.open"
platform = "android"
set = { status = "missing", gap = "Add a native document viewer." }

[[edit]]
target = "document.open"
platform = "web"
set = { notes = "The disclosure control supports keyboard activation." }
```

`set` accepts `status`, `source`, `tests`, `implemented_by`, `blocked_by`, `gap`, and `notes`. Lists replace the named field's entire list. Use `clear = ["gap"]` to remove a local field and restore the normal inheritance behavior. Each edit must set or clear at least one field. A status must have a value.

Existing independent verification remains attached to the reviewed implementation. The proposal can update tracking notes, gaps, and blockers while retaining that evidence. It rejects edits that would create or remove a verification record, change its attested status, implementation author, source or tests, or change which platform supplies its inherited evidence. Changes requiring new independent evidence use the normal review workflow.

Evidence paths resolve against the catalog's real platform roots. Use `--root PLATFORM=PATH` for an external checkout, `--require-roots` to require external evidence, and `--strict` to fail on validation warnings. By default a changed area must round-trip in its original formatting. `--allow-reformat` includes formatting changes and any YAML comment removal in the reviewable patch.
