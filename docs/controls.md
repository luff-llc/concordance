# Interactive controls

Add a `control` to a catalog entry to give a person a form for an existing CLI command or MCP tool. The entry supplies the action's ID, title and summary. The control supplies the inputs and how to invoke the action. Multiple entries can expose different commands from one executable or different tools from one server.

## Try the text counter

From the Concordance source checkout, run the following with this version of the binary on your path. The local browser host uses Python 3.9 or later.

```sh
concordance controls examples/controls --serve --cli ./examples/controls/counter.py
```

Open the loopback URL printed in the terminal. Enter `one two three` in **Passage**, leave **Count by** on **words**, and select **Count text**. The form returns `3 words`. Ctrl-C stops the host.

To try the same form against a local stdio MCP server, use an environment containing the v1 MCP Python SDK. For example, with uv installed, run the following from the same directory.

```sh
uv run --python 3.12 --with 'mcp>=1.12,<2' -- \
  concordance controls examples/controls --serve \
  --cli ./examples/controls/counter.py \
  --mcp ./examples/controls/counter.py --mcp-arg=--mcp
```

Select **MCP** under **Run using** and submit the passage again. The example implements the counting operation once and exposes it through both interfaces. [Example implementation](../examples/controls/counter.py)

## Bind an action

The example catalog declares the following fields and bindings. [Complete catalog entry](../examples/controls/catalog/text.yaml)

```yaml
control:
  inputs:
    - {name: text, label: Passage, type: string}
    - {name: unit, label: Count by, type: string, choices: [words, characters]}
  argv: [--, {input: text}, {input: unit}]
  tool: count_text
```

- `inputs` sets the display order. Each field has a unique name, a visible label and a type of `string`, `integer` or `boolean`. A string may have a list of choices. All declared inputs are required. An unchecked checkbox supplies `false`. Omit `inputs` for a button with no parameters.
- `argv` describes the arguments to the executable selected with `--cli`. Each literal or field reference becomes one argument, preserving spaces and punctuation. Include a literal `--` before positional values when the target command supports it. Integers use decimal text and booleans use `true` or `false`. Every declared input must appear in the argument vector. Use `argv: []` for an executable taking no arguments.
- `tool` names the MCP tool on the server selected with `--mcp`. Field names become keys in its typed arguments object. Use `--mcp-arg` for each fixed server startup argument. The reference host starts a fresh stdio session for each submission and displays the tool's result or error. [MCP tool calls](https://modelcontextprotocol.io/specification/2025-11-25/server/tools)
- Declare either binding or both. The host accepts submissions only for bindings with a configured executable. Launch it with a trusted catalog and tools whose actions you intend to expose. Executables use the host's working directory and account permissions.

## Reuse the contract

```sh
concordance validate examples/controls
concordance controls examples/controls > controls.json
```

The version 1 JSON document contains a `controls` array in stable entry-ID order. Each item contains `id`, `title`, `summary` and `control`. A native UI or another host can render these fields, choose a binding, and dispatch the action using its own transport. Exporting the manifest only reads the catalog. Catalogs without declared controls export an empty array.

The reference host handles one submission at a time, limits request bodies to 64 KiB, applies a 30-second action timeout, and shows up to 1 MiB of result text. A tool may have performed work before reporting an error or timing out.
