# An agent area

A page that saves links. An agent may add and tick links on the page and suggest them to the
reading app; saving them is the person's. From the Concordance source checkout:

```sh
concordance area examples/agent-area --section links --name "Save links"
```

`area-links.json` is what the command prints, as JSON. It is a copy: Colophon holds the
original in `crates/colophon-agent/conformance`, beside the rules that read it. Change it
there first.
