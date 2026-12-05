# Checking retained evidence

Pass the checkout that contains the attachment bytes. It can be a later checkout than
the subject commit named by the record. The optional second argument selects a
repo-relative record file and defaults to `check.yaml`. The checkout may sit under a linked
folder (such as `/tmp` on macOS), but it must not itself be a link, and no link inside it
is followed.

```sh
cargo run --locked --example verify_record_evidence -- examples/project-evidence/pinned
cargo run --locked --example verify_record_evidence -- examples/project-evidence/changed
```

Both synthetic checks retain the same SHA-256. The first matches. In the second,
one byte of the attachment changed. The verifier prints both digests and exits 1.

File and UI review digests cover the entire regular file, including when a reference
has a line or symbol anchor. Each attachment is limited to 8 MiB and the record to
1 MiB. A missing attachment, unsafe path, symlink, read error or digest mismatch
causes exit 1. A readable attachment without a digest is unresolved.

URLs (including the example's digest-only `ni:` URI) and structured catalog or
tracker references are listed as unresolved locally. The verifier makes no network
requests. Exit 0 means all local attachment checks completed without a rejection.
