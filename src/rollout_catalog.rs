//! Read-only assessment of behavior records across rollout targets.
use crate::{
    is_capture_key, split_anchor, symbol_spans, ui::UiCatalog, Anchor, CaptureState, Catalog,
    Entry, Issue, ReportContext, Result, RootOptions,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[derive(Debug, Serialize)]
pub struct Row {
    pub id: String,
    pub title: String,
    pub status: String,
    pub record_present: bool,
    pub verified: bool,
    pub unresolved_evidence: Vec<String>,
    pub warnings: Vec<String>,
    pub blocked_by: Vec<String>,
    pub gap: Option<String>,
}

// Whole copies inherit the parent's evidence root and prefix. A locally
// overridden record is checked against the child root, as in validate_evidence.
fn evidence_platform<'a>(catalog: &'a Catalog, entry: &Entry, target: &'a str) -> &'a str {
    let mut platform = target;
    while entry.platforms[platform].inherited {
        let Some(parent) = catalog.config.platforms[platform].inherits() else {
            break;
        };
        platform = parent;
    }
    platform
}

// JavaScript and TypeScript class or object method declarations may have no
// declaration keyword. Require a body or a typed signature to exclude calls.
fn script_method(source: &str, symbol: &str, path: &Path) -> bool {
    if !matches!(
        path.extension().and_then(|s| s.to_str()),
        Some("js" | "jsx" | "ts" | "tsx" | "cjs" | "mjs" | "cts" | "mts")
    ) {
        return false;
    }
    let modifiers =
        r"(?:(?:async|static|get|set|public|private|protected|abstract|override|readonly)\s+)*";
    let generics = r"(?:<[^;{}]+>)?";
    let parameters = r"\((?:[^();]|\([^();]*\))*\)";
    let definition = r"(?:\{|:\s*[^;{}]+[;{])";
    let name = regex::escape(symbol);
    let pattern = format!(
        r"(?m)(?:^|[{{,;])\s*{modifiers}[#*]?{name}\s*\??\s*{generics}\s*{parameters}\s*{definition}",
    );
    regex::Regex::new(&pattern).is_ok_and(|declaration| declaration.is_match(source))
}

fn anchor_problem(root: &Path, relative: &str, anchor: &Anchor) -> Option<String> {
    // The standard validator reports absent files and escapes. Only inspect a
    // canonical path under the same root, even if the checkout is changing.
    let file = root.join(relative).canonicalize().ok()?;
    if !file.starts_with(root) || !file.is_file() {
        return None;
    }
    let source = match std::fs::read_to_string(&file) {
        Ok(source) => source,
        Err(error) => return Some(format!("cannot read anchored evidence: {error}")),
    };
    match anchor {
        Anchor::Symbol(symbol) => {
            let name = Anchor::symbol_name(symbol);
            (symbol_spans(&source, name).is_empty() && !script_method(&source, name, &file))
                .then(|| format!("could not resolve declaration {symbol}"))
        }
        Anchor::Lines(_, end) if *end as usize > source.lines().count() => {
            Some(format!("line {end} is beyond the end of the file"))
        }
        _ => None,
    }
}

type Diagnostics = BTreeMap<(String, String), BTreeSet<String>>;

fn diagnostics(issues: impl IntoIterator<Item = Issue>) -> Diagnostics {
    let mut by_record = Diagnostics::new();
    for issue in issues {
        let message = if issue.reference.is_empty() {
            issue.message
        } else {
            format!("{}: {}", issue.reference, issue.message)
        };
        by_record
            .entry((issue.entry, issue.platform))
            .or_default()
            .insert(message);
    }
    by_record
}

pub(crate) fn assess_targets(
    catalog: &Catalog,
    targets: &[String],
) -> Result<BTreeMap<String, Vec<Row>>> {
    let roots = RootOptions::default().with_env(catalog);
    let mut report = catalog.validate_evidence(&roots);
    catalog.check_work_state(&mut report);
    let mut context = ReportContext::default();
    let configured: Vec<_> = targets
        .iter()
        .filter(|t| catalog.config.platforms.contains_key(*t))
        .map(String::as_str)
        .collect();
    if !configured.is_empty()
        && (catalog.directory.join("screens").exists()
            || catalog.directory.join("tokens.yaml").exists())
    {
        let ui = UiCatalog::load(&catalog.directory)?;
        context = ui
            .coverage(&catalog.directory.join("captures"), &configured)?
            .context();
        report.warnings.extend(ui.motion_token_warnings());
    }
    let mut evidence = diagnostics(report.errors.into_iter().chain(report.unchecked));
    let warnings = diagnostics(report.warnings);
    let mut origins = BTreeSet::new();
    for target in &configured {
        for entry in catalog.entries.values() {
            if entry.platforms.contains_key(*target) {
                origins.insert(evidence_platform(catalog, entry, target));
            }
        }
    }
    let available: BTreeMap<_, _> = origins
        .into_iter()
        .filter_map(|p| {
            catalog
                .platform_root(p, &roots)
                .ok()
                .flatten()
                .map(|root| (p, root))
        })
        .collect();
    let mut anchor_cache = BTreeMap::new();
    for (label, platform, reference) in catalog.evidence_items() {
        let (Some(root), Some(anchor)) = (available.get(platform), split_anchor(reference).1)
        else {
            continue;
        };
        let problem = anchor_cache
            .entry((platform, reference))
            .or_insert_with(|| {
                let relative = catalog.evidence_relative(platform, reference).ok()?;
                anchor_problem(root, relative, &anchor)
            });
        if let Some(problem) = problem {
            evidence
                .entry((label, platform.to_owned()))
                .or_default()
                .insert(format!("{reference}: {problem}"));
        }
    }
    Ok(targets
        .iter()
        .map(|target| {
            (
                target.clone(),
                rows_for_target(catalog, target, &evidence, &warnings, &context),
            )
        })
        .collect())
}

fn rows_for_target(
    catalog: &Catalog,
    target: &str,
    evidence: &Diagnostics,
    warnings: &Diagnostics,
    context: &ReportContext,
) -> Vec<Row> {
    let mut blockers = catalog.blocked_entries(target);
    let mut rows = Vec::with_capacity(catalog.entries.len());
    for entry in catalog.entries.values() {
        let record = entry.platforms.get(target);
        let mut row = Row {
            id: entry.id.clone(),
            title: entry.title.clone(),
            status: record.map_or("uncovered", |r| r.status.as_str()).to_owned(),
            record_present: record.is_some(),
            verified: false,
            unresolved_evidence: Vec::new(),
            warnings: Vec::new(),
            blocked_by: blockers
                .remove(&entry.id)
                .unwrap_or_default()
                .into_iter()
                .collect(),
            gap: record.and_then(|r| r.gap.clone()),
        };
        if let Some(record) = record {
            let origin = evidence_platform(catalog, entry, target);
            let key = (entry.id.clone(), origin.to_owned());
            let mut unresolved = evidence.get(&key).cloned().unwrap_or_default();
            let mut notes = warnings.get(&key).cloned().unwrap_or_default();
            for detail in &entry.details {
                let label = format!("{}#{}", entry.id, detail.id);
                if let Some(issues) = warnings.get(&(label.clone(), String::new())) {
                    notes.extend(issues.iter().map(|issue| format!("{label}: {issue}")));
                }
            }
            for capture in record
                .verification
                .iter()
                .flat_map(|v| &v.captures)
                .filter(|c| is_capture_key(c))
            {
                match context.captures.get(&(capture.clone(), target.to_owned())) {
                    Some(CaptureState::Produced) => {}
                    Some(CaptureState::Skipped(reason)) => {
                        unresolved.insert(format!("{capture}: capture skipped: {reason}"));
                    }
                    Some(CaptureState::Missing(reason)) => {
                        unresolved.insert(format!("{capture}: capture missing: {reason}"));
                    }
                    None => {
                        unresolved
                            .insert(format!("{capture}: capture has no declared screen state"));
                    }
                }
            }
            row.verified =
                unresolved.is_empty() && catalog.verification_gap(entry, target, context).is_none();
            row.unresolved_evidence = unresolved.into_iter().collect();
            row.warnings = notes.into_iter().collect();
        }
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Result<Catalog> {
        Catalog::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/verification-fixtures"))
    }

    fn assess(catalog: &Catalog, target: &str) -> Result<Vec<Row>> {
        assess_targets(catalog, &[target.to_owned()])?
            .remove(target)
            .ok_or_else(|| "target not assessed".into())
    }

    #[test]
    fn script_method_declarations_are_distinct_from_calls() {
        let path = Path::new("client.ts");
        assert!(script_method(
            "class C { async open(id: number): Promise<Book> {",
            "open",
            path
        ));
        assert!(script_method(
            "const api = { open(id) { return id } }",
            "open",
            path
        ));
        assert!(!script_method("open(id);", "open", path));
    }

    #[test]
    fn assess_capture_evidence_on_its_own_platform() -> Result<()> {
        let mut catalog =
            Catalog::load(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/ui-fixtures"))?;
        let entry = catalog
            .entries
            .get_mut("demo.open-screen")
            .ok_or("missing entry")?;
        for (platform, record) in &mut entry.platforms {
            let capture = if platform == "ios" {
                "demo.populated"
            } else {
                "demo.unknown"
            };
            record.implemented_by = Some("builder".into());
            record.verification = Some(serde_json::from_value(serde_json::json!({
                "by": "reviewer", "at": "2026-11-20", "commit": "0".repeat(40),
                "captures": [capture]
            }))?);
        }
        let rows = assess_targets(&catalog, &["ios".into(), "android".into(), "cli".into()])?;
        assert!(rows["ios"][0].verified);
        assert!(!rows["android"][0].verified);
        assert!(rows["android"][0].unresolved_evidence[0].contains("demo.unknown"));
        assert!(!rows["cli"][0].record_present);
        Ok(())
    }

    #[test]
    fn distinguish_absent_records_from_explicit_missing() -> Result<()> {
        let mut catalog = fixture()?;
        let row = assess(&catalog, "cli")?.pop().ok_or("missing row")?;
        assert_eq!(row.status, "uncovered");
        assert!(!row.record_present && !row.verified);
        let record = catalog
            .entries
            .get_mut("reader.open-book")
            .ok_or("missing entry")?
            .platforms
            .get_mut("ios")
            .ok_or("missing platform")?;
        record.status = crate::Status::Missing;
        record.verification = None;
        let row = assess(&catalog, "ios")?.pop().ok_or("missing row")?;
        assert_eq!(row.status, "missing");
        assert!(row.record_present && !row.verified);
        Ok(())
    }

    #[test]
    fn unresolved_symbols_and_line_ranges_withdraw_verification() -> Result<()> {
        let mut catalog = fixture()?;
        assert!(assess(&catalog, "ios")?[0].verified);
        let record = catalog
            .entries
            .get_mut("reader.open-book")
            .ok_or("missing entry")?
            .platforms
            .get_mut("ios")
            .ok_or("missing platform")?;
        record.source.extend([
            "Reader.swift#NoSuchType".into(),
            "Reader.swift:L109-L120".into(),
        ]);
        record.gap = Some("Review pending".into());
        let row = assess(&catalog, "ios")?.pop().ok_or("missing row")?;
        assert!(!row.verified);
        assert_eq!(row.unresolved_evidence.len(), 2);
        assert!(row.warnings.iter().any(|w| w.contains("still has a gap")));
        Ok(())
    }
}
