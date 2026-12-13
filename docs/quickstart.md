# Quickstart: chains in your own repository

This walks through describing one action of your command-line tool as a catalog
entry with a control, and proving it with an interaction chain. Nothing here
depends on another project; you need Rust (1.89 or later) and Git.

## Install

```sh
cargo install --locked --git https://github.com/luff-llc/concordance concordance
concordance --version
```

To try a branch before it is merged, add `--branch <name>`; to pin an exact
build, use `--rev <sha>`. `cargo install --path .` in a checkout works too.

## 1. A tool to describe

Any executable works. This one keeps a counter in `count.txt` in its working
directory and refuses to go below zero with exit code 3:

```sh
mkdir -p demo/bin && cd demo && git init -q
cat > bin/tally <<'EOF'
#!/bin/sh
n=$(cat count.txt 2>/dev/null || echo 0)
case "$1" in
  add) n=$((n + ${3:-1})) ;;
  take) [ "$n" -ge "${3:-1}" ] || { echo '{"refused":"empty"}'; exit 3; }; n=$((n - ${3:-1})) ;;
esac
echo "$n" > count.txt
printf '{"count":%s}\n' "$n"
EOF
chmod +x bin/tally
```

## 2. The catalog

```sh
mkdir -p spec/tally/catalog spec/tally/chains
cat > spec/tally/catalog.toml <<'EOF'
[platforms]
cli = "."
[report]
baseline = "cli"
target = "cli"

# The executable chain steps run, relative to the repository root.
[controls]
cli = "bin/tally"
EOF
cat > spec/tally/catalog/tally.yaml <<'EOF'
- id: tally.add
  title: Add to the count
  summary: Add one, or the given amount, to the count.
  surfaces: [cli]
  interactions: [{trigger: Run tally add, result: The new count is printed}]
  control:
    inputs:
      - {name: by, label: Amount, type: integer, required: false}
    argv: [add, {flag: --by, input: by}]
  states: [counted]
  settings: []
  data: {reads: [count.txt], writes: [count.txt]}
  copy: []
  accessibility: {label: Add, identifier: tally.add, notes: []}
  design: []
  depends_on: []
  impact: low
  platforms: {cli: {status: implemented}}
  acceptance: [{given: A count of 0, when: Add 2, then: The count is 2}]

- id: tally.take
  title: Take from the count
  summary: Take one from the count; refuse when the count would go below zero.
  surfaces: [cli]
  interactions: [{trigger: Run tally take, result: "The new count, or a refusal"}]
  control:
    argv: [take]
    refusal: {exit: [3]}
  states: [counted, refused]
  settings: []
  data: {reads: [count.txt], writes: [count.txt]}
  copy: []
  accessibility: {label: Take, identifier: tally.take, notes: []}
  design: []
  depends_on: [tally.add]
  impact: low
  platforms: {cli: {status: implemented}}
  acceptance: [{given: A count of 0, when: Take one, then: Refused}]
EOF
```

Every entry carries the fields shown; [the format](format.md) explains each one.
`{flag: --by, input: by}` passes `--by <value>` only when a step gives `by`.

## 3. A chain

```sh
cat > spec/tally/chains/tally.yaml <<'EOF'
- id: tally.count-and-refuse
  proves: [tally.add, tally.take]
  steps:
    - do: tally.add
      expect: {json: {"$.count": 1}}
    - do: tally.add
      with: {by: 2}
      expect: {json: {"$.count": 3}}
    - edit: {file: count.txt, content: "0\n"}
    - do: tally.take
      expect: {refused: true, json: {"$.refused": empty}}
EOF
concordance validate spec/tally
concordance chain run spec/tally
```

Each chain runs in a fresh empty directory (or a copy of `given.fixture`), so
`count.txt` starts absent. The `edit` step changes a file between steps, here to
reset the count, which is also how a chain tampers with a record to prove a
later step refuses it. `--cli path` overrides `[controls] cli` for one run.

See [interaction chains](chains.md) for every step and expectation, and
[controls](controls.md) for argv, MCP tools and refusals.
