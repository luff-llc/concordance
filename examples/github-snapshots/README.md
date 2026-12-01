# GitHub snapshot example

Read a single PR with an authenticated GitHub CLI:

```sh
cargo run --locked --example github_snapshot -- --repo example-org/example-repo --pr 17 --revision auto
```

Replace the repository and PR number with your target. `auto` selects the merge
commit for a merged PR and the head otherwise. `head` always selects the PR head;
`merge` requires a merged PR. The adapter collects check runs for the full
selected SHA (including reruns) and rejects a run with a missing or different
head SHA. It reads the PR before and after collecting the pages to detect a
changed head, a change in merge status, or a changed merge SHA for a merged PR.
Each response for a merged PR must include a full merge SHA, even when selecting
the head revision.
An unmerged PR's test-merge SHA is never selected and does not have to stay
stable. This is not an atomic view of comment edits or check status updates.

Replay the synthetic cases without GitHub CLI access:

```sh
cargo run --locked --example github_snapshot -- --fixture examples/github-snapshots/merged
cargo run --locked --example github_snapshot -- --fixture examples/github-snapshots/wrong-check-head
```

Both fixtures use invented source data. The first should exit 0; the second
differs only in the check run's head SHA, which points to the PR head instead
of the selected merge commit, and should exit nonzero.

To replay saved response bodies, create a directory with these files:

| File | Contents |
| --- | --- |
| `snapshot.json` | Target: `repository` (`owner/repo`), positive `number`, optional `revision` (`auto`, `head`, or `merge`) |
| `pull-start.json`, `pull-end.json` | PR responses taken before and after fetching the collections |
| `issue-comments-N.json` | Issue comment array |
| `reviews-N.json` | Pull request review array |
| `inline-comments-N.json` | Pull request review comment array |
| `check-suites-1.json`, `check-suites-end.json` | Check suites responses for the selected commit (`per_page=1`), taken before and after fetching check runs |
| `check-runs-N.json` | Check runs response for the selected commit (`filter=all`) |

GitHub returns runs from only the 1,000 most recent check suites on a commit.
The adapter reads the check suite count before and after fetching runs. It
rejects the snapshot if either count exceeds 1,000 or if the counts differ,
because it cannot establish completeness. Each response must contain a
`check_suites` array with zero rows if the count is zero and exactly one row
otherwise. Any returned row must carry a numeric ID and a full head SHA that
matches the selected commit, ignoring case. With one suite, its ID must match
across both reads and every run must identify that suite. Zero suites require
zero check runs, and the number of distinct suite IDs across both suite
responses and all runs cannot exceed the suite count.

For the paginated collections, start `N` at 1 and request `per_page=100`, up to
ten pages per collection. An array collection ends with a page of fewer than
100 items; check runs also use the response's `total_count`. Save empty
responses too; a missing page is an error, not an empty result. Each response
may contain at most 2 MiB.
