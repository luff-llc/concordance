//! Build one reviewable patch for ordered edits to platform records.
use crate::edit::{render, style_of};
use crate::set::{key, platform_record_mut, split_target, surface_of};
use crate::{fail, inherit, inheritance_order, Catalog, Config, Result, ValidationReport};
use serde::Deserialize;
use serde_json::Value as Json;
use serde_yaml::Value;
use similar::TextDiff;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::fs;
use std::path::Path;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
    version: u32,
    edit: Vec<Edit>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    target: String,
    platform: String,
    #[serde(default)]
    set: BTreeMap<String, Value>,
    #[serde(default)]
    clear: Vec<String>,
}

const FIELDS: &[&str] = &[
    "status",
    "source",
    "tests",
    "implemented_by",
    "blocked_by",
    "gap",
    "notes",
];

impl Edit {
    fn check(&self) -> Result<()> {
        let (entry, detail) = split_target(&self.target);
        let surface = surface_of(&self.target);
        if !crate::schema::valid_id(entry)
            || detail.is_some_and(|d| !crate::schema::valid_slug(d))
            || (detail.is_some() && surface.is_some())
            || surface.is_some_and(|s| !crate::surfaces::valid_surface_id(s))
        {
            return fail(format!("invalid proposal target {:?}", self.target));
        }
        if self.set.is_empty() && self.clear.is_empty() {
            return fail("an edit needs at least one field to set or clear");
        }
        for field in self.set.keys().chain(self.clear.iter()) {
            if !FIELDS.contains(&field.as_str()) {
                return fail(format!(
                    "cannot edit {field:?}; permitted fields: {}",
                    FIELDS.join(", ")
                ));
            }
        }
        for field in &self.clear {
            if field == "status" || self.set.contains_key(field) {
                return fail(format!("cannot clear {field:?} in this edit"));
            }
        }
        Ok(())
    }

    fn apply(&self, value: &mut serde_yaml::Mapping, config: &Config) -> Result<()> {
        if !config.platforms.contains_key(&self.platform) {
            return fail(format!("unknown platform: {}", self.platform));
        }
        let (entry, detail) = split_target(&self.target);
        let status = self
            .set
            .get("status")
            .map(|s| serde_yaml::from_value(s.clone()))
            .transpose()?;
        let record = platform_record_mut(
            value,
            entry,
            detail,
            surface_of(&self.target),
            &self.platform,
            status,
        )?
        .ok_or_else(|| {
            format!(
                "{} has no local {} record; set its status to create one",
                self.target, self.platform
            )
        })?;
        for field in &self.clear {
            record.remove(field.as_str());
        }
        for (field, value) in &self.set {
            record.insert(key(field), value.clone());
        }
        Ok(())
    }
}

// Compare the independent evidence and the implementation it attests to, including
// effective records inherited by another platform. Tracking notes can change freely.
type Proofs = BTreeMap<(String, String), Json>;

fn proofs(entry: &Value, order: &[(String, String)], config: &Config) -> Result<Proofs> {
    let raw = serde_json::to_value(entry)?;
    let mut value = raw.clone();
    let inherited = inherit(&mut value, order, &config.surfaces);
    let mut found = BTreeMap::new();
    let mut scan = |holder: &Json, detail: Option<usize>| {
        let Some(platforms) = holder["platforms"].as_object() else {
            return;
        };
        for (platform, record) in platforms {
            let id = holder["id"].as_str().unwrap_or_default();
            let label = if detail.is_some() {
                format!("{}#{id}", value["id"].as_str().unwrap_or_default())
            } else {
                id.to_owned()
            };
            let mut inspect = |label: String, surface: Option<&str>, r: &Json| {
                if !r["verification"].is_null() {
                    let mut origin = platform.as_str();
                    // A surface can inherit its review independently of the enclosing record.
                    while match surface {
                        Some(id) => {
                            raw["platforms"][origin]["surfaces"][id]["verification"].is_null()
                        }
                        None => inherited.iter().any(|(i, p)| *i == detail && p == origin),
                    } {
                        let Some((_, parent)) = order.iter().find(|(child, _)| child == origin)
                        else {
                            break;
                        };
                        origin = parent;
                    }
                    found.insert(
                        (label, platform.clone()),
                        serde_json::json!([
                            origin,
                            r["verification"],
                            r["status"],
                            r["source"],
                            r["tests"],
                            r["implemented_by"]
                        ]),
                    );
                }
            };
            inspect(label.clone(), None, record);
            if let Some(surfaces) = record["surfaces"].as_object() {
                for (surface, sub) in surfaces {
                    inspect(format!("{label}@{surface}"), Some(surface), sub);
                }
            }
        }
    };
    scan(&value, None);
    if let Some(details) = value["details"].as_array() {
        for (i, detail) in details.iter().enumerate() {
            scan(detail, Some(i));
        }
    }
    Ok(found)
}

struct Changes(BTreeMap<String, (String, String)>);

impl Changes {
    /// Paths are relative to the catalog. Every hunk is computed from the same
    /// original bytes used to construct the candidate, including uncommitted edits.
    fn patch(&self) -> Result<String> {
        let mut patch = String::new();
        for (file, (original, candidate)) in &self.0 {
            let diff = TextDiff::from_lines(original, candidate);
            write!(
                patch,
                "{}",
                diff.unified_diff()
                    .header(&format!("a/{file}"), &format!("b/{file}"))
            )?;
        }
        Ok(patch)
    }
}

/// Validate the combined candidate and return its catalog-relative patch. The original
/// area files and independent review records are never modified.
pub fn preview(
    dir: &Path,
    plan: &Path,
    allow_reformat: bool,
    options: crate::RootOptions,
    strict: bool,
) -> Result<(String, ValidationReport)> {
    let batch: Batch = toml::from_str(&fs::read_to_string(plan)?)?;
    if batch.version != 1 || batch.edit.is_empty() {
        return fail("expected a version 1 proposal with at least one [[edit]]");
    }
    let mut by_entry: BTreeMap<&str, Vec<&Edit>> = BTreeMap::new();
    for edit in &batch.edit {
        edit.check()?;
        by_entry
            .entry(split_target(&edit.target).0)
            .or_default()
            .push(edit);
    }
    let mut changes = Changes(BTreeMap::new());
    let mut seen = BTreeSet::new();
    let (catalog, mut report) = Catalog::load_areas(dir, false, |file, config, text| {
        let original: Value = serde_yaml::from_str(text)?;
        let edits_for = |entry: &Value| by_entry.get_key_value(entry.get("id")?.as_str()?);
        if !original
            .as_sequence()
            .is_some_and(|rows| rows.iter().any(|r| edits_for(r).is_some()))
        {
            return Ok(original);
        }
        let mut value = original.clone();
        let order = inheritance_order(config);
        for (old, new) in original
            .as_sequence()
            .into_iter()
            .flatten()
            .zip(value.as_sequence_mut().into_iter().flatten())
        {
            let Some((&id, edits)) = edits_for(old) else {
                continue;
            };
            seen.insert(id);
            let mapping = new.as_mapping_mut().ok_or("expected an entry mapping")?;
            for edit in edits {
                edit.apply(mapping, config)
                    .map_err(|e| format!("{} ({}): {e}", edit.target, edit.platform))?;
            }
            if old != new {
                let before = proofs(old, &order, config)?;
                let after = proofs(new, &order, config)?;
                if let Some(key) = before
                    .keys()
                    .chain(after.keys())
                    .find(|key| before.get(*key) != after.get(*key))
                {
                    return fail(format!("{} ({}): edit would change independently recorded verification or its implementation evidence; request a separate review", key.0, key.1));
                }
            }
        }
        if value == original {
            return Ok(value);
        }
        let style = style_of(text);
        let trailing = &text[text.trim_end().len()..];
        if !allow_reformat && render(&original, style, trailing)? != text {
            return fail("rewriting would change formatting beyond the edit; pass --allow-reformat to include it in the preview");
        }
        let path = file
            .strip_prefix(dir)?
            .to_str()
            .ok_or("non-UTF8 area file")?
            .replace(std::path::MAIN_SEPARATOR, "/");
        changes
            .0
            .insert(path, (text.to_owned(), render(&value, style, trailing)?));
        Ok(value)
    })?;
    for id in by_entry
        .keys()
        .filter(|id| !seen.contains(**id) && !catalog.entries.contains_key(**id))
    {
        report.error("proposal", id, "", "", "unknown entry in proposal");
    }
    let report = catalog.finish_validation(report, options, strict)?;
    Ok((changes.patch()?, report))
}
