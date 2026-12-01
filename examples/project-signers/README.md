# Project signer pilot

`cargo run --locked --example project_signer -- examples/project-signers/authorized`
verifies an OpenSSH detached signature over the exact bytes of `record.toml` in the
`concordance/project-record` namespace. The example reads the project, repository
and action from those signed bytes. It prints the verified principal, key fingerprint,
named delegator, scope and trust revision. It requires `ssh-keygen` with SSHSIG support.

Run the fixture harness from the root of a trusted checkout. It resolves the candidate
directory from the argument and selects the synthetic policy from that checkout's
`examples/project-signers/trusted/`, not from the candidate directory.
The `unknown`, `revoked`, `aliased` and `out-of-scope` scenarios each exit
with status 1. To regenerate the synthetic material, run
`sh examples/project-signers/regenerate.sh` from the repository root. The script generates
test-only keys in a temporary directory and removes them when it exits; only public
keys and detached signatures are kept.

Real verifiers must select their trust source independently of candidate input.
Use a verifier-controlled local policy path outside the candidate checkout with an
explicit revision label, or read the policy blob at a previously trusted full Git
commit ID. Never use a candidate branch, revision, or worktree as the source of
authority for its own records. Report the candidate checkout and, for Git inputs,
its actual commit ID. Check that the scope from the signed bytes is the scope of the
operation being admitted. The policy—not credit, signature validity alone, or a
name asserted by the record—binds a key to a canonical principal and documents who
delegated authority. Principal, delegator, project, repository, and local policy
revision identifiers must use visible ASCII characters without whitespace.
A key marked revoked cannot act in any scope in that policy.
Verification does not authenticate the named delegator separately from the trusted
policy.
