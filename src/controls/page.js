const root = document.querySelector("#controls");

function element(tag, text) {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  return node;
}

function select(options) {
  const node = element("select");
  for (const [value, text] of options) node.add(new Option(text, value));
  return node;
}

function editor(field) {
  const optional = field.required === false;
  if (field.choices || (optional && field.type === "boolean")) {
    const values = field.choices || ["true", "false"];
    const options = values.map(value => [value, value]);
    if (optional) options.unshift(["", "Unspecified"]);
    return select(options);
  }
  const node = element("input");
  node.type = field.type === "boolean" ? "checkbox" : "text";
  if (field.type === "integer") {
    node.inputMode = "numeric";
    node.pattern = "-?[0-9]+";
    node.title = "Enter a whole number.";
  }
  node.required = !optional && field.type !== "boolean";
  return node;
}

function labelled(form, text, node) {
  const label = element("label", text);
  label.append(node);
  form.append(label);
  return node;
}

function render(row) {
  const section = element("section");
  section.append(element("h2", row.title), element("p", row.summary));
  if (row.control.requires?.length) {
    const grants = row.control.requires.map(grant => {
      const kinds = grant.kinds?.length ? " (" + grant.kinds.join(", ") + ")" : "";
      return grant.scope + " · " + grant.access + kinds;
    });
    section.append(element("p", "Access required: " + grants.join(", ")));
  }
  if (!row.bindings.length) {
    section.append(element("p", "Start this host with the adapter for this action."));
    return section;
  }
  const form = element("form");
  const fields = row.control.inputs.map(field =>
    [field, labelled(form, field.label + (field.required === false ? " (optional)" : ""), editor(field))]);
  const binding = select(row.bindings.map(kind => [kind, kind.toUpperCase()]));
  if (row.bindings.length > 1) labelled(form, "Run using", binding);
  const run = element("button", row.title);
  const output = element("output");
  output.setAttribute("aria-live", "polite");
  form.append(run, output);
  form.addEventListener("submit", async event => {
    event.preventDefault();
    if (run.disabled) return;
    const values = Object.fromEntries(fields
      .filter(([field, node]) => field.required !== false || node.value !== "")
      .map(([field, node]) => [field.name, node.type === "checkbox" ? String(node.checked) : node.value]));
    run.disabled = true;
    output.textContent = "Running…";
    try {
      const response = await fetch("/run", {
        method: "POST", headers: {"Content-Type": "application/json"},
        body: JSON.stringify({id: row.id, binding: binding.value, values})
      });
      const result = await response.json();
      output.textContent = response.ok ? result : "Action failed. " + result;
    } catch (error) {
      output.textContent = "Could not reach the local host. " + error.message;
    } finally {
      run.disabled = false;
    }
  });
  section.append(form);
  return section;
}

async function load() {
  try {
    const response = await fetch("/controls");
    if (!response.ok) throw new Error("Could not load the controls.");
    const rows = await response.json();
    root.append(...rows.map(render));
    if (!rows.length) root.textContent = "This catalog has no declared controls.";
  } catch (error) {
    root.textContent = error.message;
  } finally {
    root.setAttribute("aria-busy", "false");
  }
}

load();
