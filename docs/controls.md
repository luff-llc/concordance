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

- `inputs` sets the display order. Each field has a unique name, a visible label and a type of `string`, `integer` or `boolean`. A string may have a list of choices. Each input is required by default. An unchecked checkbox supplies `false`. Use `required: false` for a field that can be omitted, such as a page cursor. Optional booleans offer Unspecified, true and false. Omit `inputs` for a button with no parameters.
- `argv` describes the arguments to the executable selected with `--cli`. Each literal or field reference becomes one argument, preserving spaces and punctuation. Include a literal `--` before positional values when the target command supports it. Integers use decimal text and booleans use `true` or `false`. A positional binding includes each field in the argument vector. `{flag: --copy, input: copy}` adds the flag and the value; when an optional (`required: false`) input is not given, both are left out. An optional input can only be bound this way, not positionally. Controls that send their JSON arguments on standard input can keep the entire argument vector fixed. Use `argv: []` for an executable taking no arguments.
- `tool` names the MCP tool on the server selected with `--mcp`. By default, field names become keys in its typed arguments object. Use `--mcp-arg` for each fixed server startup argument. The reference host starts a fresh stdio session for each submission and displays the tool's result or error. [MCP tool calls](https://modelcontextprotocol.io/specification/2025-11-25/server/tools)
- Declare either binding or both. The host accepts submissions only for bindings with a configured executable. Launch it with a trusted catalog and tools whose actions you intend to expose. Executables use the host's working directory and account permissions.

## Bind a CLI with JSON input and an MCP tool

The saved-article example uses Colophon's shared agent CLI and stdio MCP server. Choose a member that has already joined the library with the appropriate grant. The following command selects the same member, `reader`, in both processes. Run it with a Python environment that includes the MCP SDK and a Colophon build with agent access. [Saved-article controls](../examples/saved-controls/catalog/saved.yaml)

```sh
concordance controls examples/saved-controls --serve \
  --cli colophon --cli-arg=--as --cli-arg=reader \
  --mcp colophon --mcp-arg=--as --mcp-arg=reader --mcp-arg=mcp
```

A custom member directory can be selected by setting `COLOPHON_HOME` in the host environment. Add `--mcp-env COLOPHON_HOME` to forward that setting to the MCP server. Use `--mcp-env NAME` for each additional host setting the MCP process needs.

The catalog declares the tool name once. `{use: tool}` places it in the argument vector, and `stdin: arguments` sends the JSON object to the executable on standard input. For MCP the host passes the same object to `tools/call`. The form accepts only declared fields. Choosing the first page of the unread shelf produces this invocation.

```text
CLI argv       --as reader --json query reading.saved__items --input -
CLI stdin      {"query":{"shelf":"unread","sort":"newest","direction":"descending"},"limit":50}
MCP tool       reading.saved__items
MCP arguments  {"query":{"shelf":"unread","sort":"newest","direction":"descending"},"limit":50}
```

- The optional `arguments` template builds a named JSON object from literals, objects, arrays and field references such as `{$input: shelf}`. A reference fills the entire JSON value, preserving its type. An absent optional field omits the containing property. A reference with a literal `default` keeps the property with that value instead. An optional array element needs a default to preserve its position.
- The article list returns a continuation cursor when more rows are available. Submit that cursor with the same shelf to read the next page. **Read a saved article** opens the retained text by article ID. When a page has a `next` object, submit its article ID, source, byte offset and limit to continue. The result includes the article metadata and final URL. Each fragment carries its passage ID and UTF-16 start position. The first fragment of a section heading includes its level.
- **List highlights** accepts an optional article ID and cursor. Leave the ID empty for library-wide results. **Read a highlight** takes a thread ID and returns its anchor and personal note. A conflicted thread returns its heads, which can each be inspected by entering a revision ID.
- **Mark an article as read** uses `call`, the article ID, and the state revision from `reading.saved__item` (`heads.state`). Leave the revision empty only if the observed state head was null. The resulting `expect` is then explicitly null. The library handles conflicting edits.
- `refusal: {exit: [3], mcp: {code: refused}}` identifies a refusal on each binding. The CLI must exit with a listed code. An MCP tool must return `isError: true` and include every declared field and value in its `structuredContent` object. The example counter returns this marker for an unsupported unit. A generic tool exception fails the step. [Interaction chains](chains.md#refusals)
- `requires` describes the tool provider's grant vocabulary. Each entry names a `scope`, an `access` level and optionally specific operation `kinds`. The manifest and form show what the action needs. Colophon checks the acting member's signed grant on invocation and decides whether to read, write, propose or refuse. When the caller reaches a provider through Ligature, the device adapter and its upstream member determine the caller's effective access.

### Check the connection against a Home

Ligature's optional Tawny rehearsal creates a local Home with three fixture articles and a read-only member. Set `CONCORDANCE_TAWNY_CHECK` to the absolute path of `tests/control_saved_home.py` and `CONCORDANCE_BIN` to this build of Concordance before running that rehearsal, with the MCP Python environment on `PATH`. The check starts the reference host, submits the same form through each binding, compares the complete article rows, pages through a retained passage, matches the highlight and its note to the source text, and checks the member's refusal to mark an article as read. Ligature's part of the rehearsal exercises its remote tunnel separately. [Form checks](../tests/control_saved_home.py)

## Reuse the contract

```sh
concordance validate examples/controls
concordance controls examples/controls > controls.json
```

The JSON document contains a `controls` array in stable entry-ID order. Each item contains `id`, `title`, `summary` and `control`. A native UI or another host can render these fields, choose a binding, and dispatch the action using its own transport. Exporting the manifest only reads the catalog. Catalogs without declared controls export an empty array. A document using JSON parameter templates, shared tool references, CLI standard input, flagged CLI arguments (`{flag, input}`), optional fields, access metadata, CLI refusal exit codes or MCP refusal markers declares version 2. A catalog using only version 1 fields exports version 1. A host should reject versions it cannot interpret before offering actions.

The reference host handles one submission at a time, limits request bodies to 64 KiB, applies a 30-second action timeout, and shows up to 1 MiB of result text. A tool may have performed work before reporting an error or timing out.
