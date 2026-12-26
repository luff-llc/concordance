//! Portable form descriptions and their CLI / MCP bindings.
use crate::{Catalog, ValidationReport};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Control {
    #[serde(default)]
    pub inputs: Vec<Input>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub argv: Option<Vec<Argument>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// JSON object shared by the CLI's standard input and the MCP tool.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdin: Option<Stdin>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requires: Vec<Grant>,
    /// How each binding identifies an application refusal.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refusal: Option<Refusal>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Refusal {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exit: Vec<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stdin {
    Arguments,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub scope: String,
    pub access: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Argument {
    Literal(String),
    /// `{flag: --copy, input: copy}`: the flag and the value, or neither when an
    /// optional input is not given.
    Flag {
        flag: String,
        input: String,
    },
    Field {
        input: String,
    },
    Shared {
        r#use: SharedArgument,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SharedArgument {
    Tool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub name: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: InputType,
    #[serde(default = "required", skip_serializing_if = "is_required")]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// What each item of a list has.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub of: Vec<Input>,
    /// How many items a list may have.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub most: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum InputType {
    String,
    Integer,
    Boolean,
    /// A web address. For an agent's action only.
    Address,
    /// Items with inputs of their own. For an agent's action only.
    List,
}

/// The most items one press may bring.
const MAX_ITEMS: usize = 200;

fn required() -> bool {
    true
}
fn is_required(value: &bool) -> bool {
    *value
}

impl Control {
    fn needs_v2(&self) -> bool {
        self.arguments.is_some()
            || self.stdin.is_some()
            || !self.requires.is_empty()
            || self.refusal.is_some()
            || self.inputs.iter().any(|field| !field.required)
            || self
                .argv
                .iter()
                .flatten()
                .any(|arg| matches!(arg, Argument::Shared { .. } | Argument::Flag { .. }))
    }

    pub(crate) fn validate(&self, entry: &str, report: &mut ValidationReport) {
        let mut error = |message: String| report.error("control", entry, "", "control", &message);
        let names = check_inputs(&self.inputs, &mut error);
        for field in &self.inputs {
            if matches!(field.kind, InputType::Address | InputType::List) {
                error(format!(
                    "input {}: only agent.inputs take an address or a list",
                    field.name
                ));
            }
        }
        if self.stdin.is_some() && self.argv.is_none() {
            error("stdin requires a CLI argument vector".into());
        }
        if let Some(r) = &self.refusal {
            if !r.exit.is_empty() && self.argv.is_none() {
                error("refusal exit codes require a CLI argument vector".into());
            }
            if r.mcp.is_some() && self.tool.is_none() {
                error("an MCP refusal marker requires a tool".into());
            }
        }
        if let Some(template) = &self.arguments {
            if self.stdin.is_none() && self.tool.is_none() {
                error("arguments require an MCP tool or CLI JSON input".into());
            }
            if template.contains_key("$input") {
                error("arguments must be an object with named parameters".into());
            }
            let mut used = BTreeSet::new();
            for value in template.values() {
                check_parameter(value, &self.inputs, false, &mut used, &mut error);
            }
            for name in names.difference(&used) {
                error(format!("arguments omit input {name}"));
            }
        }
        if let Some(args) = &self.argv {
            let mut used = BTreeSet::new();
            for arg in args {
                match arg {
                    Argument::Field { input } => {
                        if !names.contains(input) {
                            error(format!("argv references unknown input {input}"));
                        }
                        if self
                            .inputs
                            .iter()
                            .any(|field| field.name == *input && !field.required)
                        {
                            error(format!(
                                "optional input {input} cannot be a positional argument; use {{flag, input}}"
                            ));
                        }
                        used.insert(input);
                    }
                    Argument::Flag { input, .. } => {
                        if !names.contains(input) {
                            error(format!("argv references unknown input {input}"));
                        }
                        used.insert(input);
                    }
                    Argument::Shared { .. } if self.tool.is_none() => {
                        error("argv uses the tool name but no tool is declared".into());
                    }
                    _ => {}
                }
            }
            if self.stdin.is_none() {
                for name in names.difference(&used) {
                    error(format!("argv omits input {name}"));
                }
            }
        }
    }
}

/// The input names, after reporting the rules every input list follows.
pub(crate) fn check_inputs<'a>(
    inputs: &'a [Input],
    error: &mut impl FnMut(String),
) -> BTreeSet<&'a String> {
    let mut names = BTreeSet::new();
    for field in inputs {
        if !names.insert(&field.name) {
            error(format!("duplicate input {}", field.name));
        }
        if !field.choices.is_empty() && field.kind != InputType::String {
            error(format!("choices require a string input: {}", field.name));
        }
        if field.kind == InputType::List {
            if field.of.is_empty() {
                error(format!("list input {} needs of", field.name));
            }
            if field.of.iter().any(|item| item.kind == InputType::List) {
                error(format!("list input {} holds another list", field.name));
            }
            if field
                .most
                .is_some_and(|most| !(1..=MAX_ITEMS).contains(&most))
            {
                error(format!("most of {} must be 1 to {MAX_ITEMS}", field.name));
            }
            check_inputs(&field.of, error);
        } else if !field.of.is_empty() || field.most.is_some() {
            error(format!("of and most require a list input: {}", field.name));
        }
    }
    names
}

fn check_parameter<'a>(
    value: &Value,
    fields: &'a [Input],
    array_element: bool,
    used: &mut BTreeSet<&'a String>,
    error: &mut impl FnMut(String),
) {
    match value {
        Value::Object(obj) if obj.contains_key("$input") => {
            let name = obj["$input"].as_str().unwrap_or_default();
            if obj.keys().any(|k| k != "$input" && k != "default") {
                error(format!("unexpected property on $input reference {name}"));
            }
            if let Some(field) = fields.iter().find(|field| field.name == name) {
                used.insert(&field.name);
                if array_element && !field.required && !obj.contains_key("default") {
                    error(format!("optional array element {name} needs a default"));
                }
            } else {
                error(format!("arguments reference unknown input {name:?}"));
            }
        }
        Value::Object(obj) => {
            for child in obj.values() {
                check_parameter(child, fields, false, used, error);
            }
        }
        Value::Array(items) => {
            for item in items {
                check_parameter(item, fields, true, used, error);
            }
        }
        _ => {}
    }
}

/// The same document can drive a native or web client. Entries are in stable ID order.
pub fn manifest(catalog: &Catalog) -> Value {
    let mut version = 1;
    let controls: Vec<_> = catalog
        .entries
        .values()
        .filter_map(|entry| {
            let control = entry.control.as_ref()?;
            if control.needs_v2() {
                version = 2;
            }
            Some(json!({
                "id": entry.id, "title": entry.title, "summary": entry.summary,
                "control": control
            }))
        })
        .collect();
    json!({"version": version, "controls": controls})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Result;

    #[test]
    fn manifest_only_exposes_declared_actions() -> Result<()> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let example = manifest(&Catalog::load(root.join("examples/controls"))?);
        assert_eq!(example["controls"][0]["control"]["tool"], "count_text");
        assert_eq!(example["controls"][0]["id"], "text.count");
        let legacy = manifest(&Catalog::load(root.join("tests/fixtures"))?);
        assert_eq!(legacy, json!({"version": 1, "controls": []}));
        Ok(())
    }

    #[test]
    fn exports_versioned_shared_bindings() -> Result<()> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let current = manifest(&Catalog::load(root.join("examples/saved-controls"))?);
        assert_eq!(current["version"], 2);
        let controls = current["controls"]
            .as_array()
            .ok_or("controls are an array")?;
        let binding = |id: &str| {
            controls
                .iter()
                .find(|row| row["id"] == id)
                .map(|row| &row["control"])
        };
        let read = binding("saved.list-articles").ok_or("missing list control")?;
        assert_eq!(read["tool"], "reading.saved__items");
        assert_eq!(read["argv"][2], json!({"use": "tool"}));
        assert_eq!(read["stdin"], "arguments");
        assert_eq!(
            read["requires"],
            json!([{"scope": "reading.saved", "access": "read"}])
        );
        assert_eq!(read["arguments"]["cursor"], json!({"$input": "cursor"}));
        let write = binding("saved.mark-read").ok_or("missing mark-read control")?;
        assert_eq!(
            write["arguments"]["expect"],
            json!({"$input": "state", "default": null})
        );
        // The counter declares its refusal exit code, which a version 1 host cannot interpret.
        assert_eq!(
            manifest(&Catalog::load(root.join("examples/controls"))?)["version"],
            2
        );
        Ok(())
    }

    #[test]
    fn malformed_bindings_fail_validation_before_serving() -> Result<()> {
        for (bad, reason) in [
            (
                json!({"tool": "search", "stdin": "arguments"}),
                "stdin requires",
            ),
            (json!({"argv": [{"use": "tool"}]}), "no tool is declared"),
            (json!({"argv": [], "arguments": {}}), "arguments require"),
            (
                json!({"tool": "search", "arguments": {"query": {"name": {"$input": "missing"}}}}),
                "unknown input",
            ),
            (
                json!({"tool": "search", "inputs": [{"name":"tags", "type":"string", "label":"Tags", "required":false}],
                "arguments":{"tags":[{"$input":"tags"}]}}),
                "needs a default",
            ),
        ] {
            let control: Control = serde_json::from_value(bad)?;
            let mut report = ValidationReport::default();
            control.validate("saved.search", &mut report);
            assert!(
                report
                    .errors
                    .iter()
                    .any(|issue| issue.message.contains(reason)),
                "{report}"
            );
        }
        Ok(())
    }

    #[test]
    fn checks_field_identity_choices_and_argument_references() -> Result<()> {
        let control = serde_json::from_value::<Control>(json!({
            "inputs": [
                {"name": "mode", "label": "Mode", "type": "integer", "choices": ["one"]},
                {"name": "mode", "label": "Repeat", "type": "boolean"}
            ],
            "argv": [{"input": "other"}]
        }))?;
        let mut report = ValidationReport::default();
        control.validate("example.action", &mut report);
        let error = report
            .into_result()
            .expect_err("invalid binding")
            .to_string();
        for expected in [
            "choices require a string",
            "duplicate input",
            "unknown input",
            "omits input",
        ] {
            assert!(error.contains(expected), "missing {expected} in {error}");
        }
        Ok(())
    }
}
