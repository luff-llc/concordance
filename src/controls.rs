//! Portable form descriptions and their CLI / MCP bindings.
use crate::{Catalog, ValidationReport};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Argument {
    Literal(String),
    Field { input: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub name: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: InputType,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum InputType {
    String,
    Integer,
    Boolean,
}

impl Control {
    pub(crate) fn validate(&self, entry: &str, report: &mut ValidationReport) {
        let mut error = |message: String| report.error("control", entry, "", "control", &message);
        let mut names = BTreeSet::new();
        for field in &self.inputs {
            if !names.insert(&field.name) {
                error(format!("duplicate input {}", field.name));
            }
            if !field.choices.is_empty() && field.kind != InputType::String {
                error(format!("choices require a string input: {}", field.name));
            }
        }
        if let Some(args) = &self.argv {
            let mut used = BTreeSet::new();
            for arg in args {
                if let Argument::Field { input } = arg {
                    if !names.contains(input) {
                        error(format!("argv references unknown input {input}"));
                    }
                    used.insert(input);
                }
            }
            for name in names.difference(&used) {
                error(format!("argv omits input {name}"));
            }
        }
    }
}

/// The same document can drive a native or web client. Entries are in stable ID order.
pub fn manifest(catalog: &Catalog) -> Value {
    let controls: Vec<_> = catalog
        .entries
        .values()
        .filter_map(|entry| {
            let control = entry.control.as_ref()?;
            Some(json!({
                "id": entry.id, "title": entry.title, "summary": entry.summary,
                "control": control
            }))
        })
        .collect();
    json!({"version": 1, "controls": controls})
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
