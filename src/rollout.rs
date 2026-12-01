//! Read-only rollout planning across behavior catalogs and target platforms.
use crate::rollout_catalog::{assess_targets, Row};
use crate::rollout_evidence::{
    EvidenceStatus, RolloutArtifact, RolloutEvidence, RolloutPrerequisite,
};
use crate::{Catalog, Result};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Display, Formatter};
use std::path::{Path, PathBuf};

#[derive(Serialize)]
pub struct Report {
    pub catalogs: Vec<AppReport>,
}

#[derive(Serialize)]
pub struct AppReport {
    pub catalog: String,
    pub baseline: String,
    pub behaviors: usize,
    pub baseline_records: usize,
    pub inventory_guidance: Option<String>,
    pub targets: Vec<TargetReport>,
}

#[derive(Serialize)]
pub struct TargetReport {
    pub platform: String,
    pub platform_configured: bool,
    pub recorded: usize,
    pub uncovered: usize,
    pub implemented: usize,
    pub independently_verified: usize,
    pub packaging: Vec<RolloutArtifact>,
    pub deployment: Vec<RolloutArtifact>,
    pub prerequisites: Vec<RolloutPrerequisite>,
    pub behaviors: Vec<Row>,
}

impl TargetReport {
    fn new(platform: &str, catalog: &Catalog, rows: Vec<Row>) -> Self {
        let recorded = rows.iter().filter(|r| r.record_present).count();
        Self {
            platform: platform.to_owned(),
            platform_configured: catalog.config.platforms.contains_key(platform),
            recorded,
            uncovered: rows.len() - recorded,
            implemented: rows.iter().filter(|r| r.status == "implemented").count(),
            independently_verified: rows.iter().filter(|r| r.verified).count(),
            packaging: Vec::new(),
            deployment: Vec::new(),
            prerequisites: Vec::new(),
            behaviors: rows,
        }
    }
}

/// Load each catalog once. The product/platform pair scopes delivery evidence, while
/// a provider prerequisite attaches to one consumer behavior within that pair.
pub fn plan(dirs: &[PathBuf], platforms: &[String], evidence: Option<&Path>) -> Result<Report> {
    if dirs.is_empty() || platforms.is_empty() {
        return Err("provide at least one catalog and one --platform".into());
    }
    let mut seen = BTreeSet::new();
    for platform in platforms {
        if platform.trim().is_empty() || !seen.insert(platform) {
            return Err(format!("empty or repeated rollout platform {platform:?}").into());
        }
    }
    let mut catalogs = BTreeMap::new();
    let mut names = Vec::new();
    for dir in dirs {
        let path = dir
            .canonicalize()
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        let name = dir
            .file_name()
            .or_else(|| path.file_name())
            .and_then(|s| s.to_str())
            .ok_or("catalog directory needs a name")?
            .to_owned();
        let catalog = Catalog::load_for_inventory(&path)?;
        if catalogs.insert(name.clone(), catalog).is_some() {
            return Err(format!("two catalog directories use the rollout name {name:?}").into());
        }
        names.push(name);
    }
    let evidence = evidence
        .map(RolloutEvidence::load)
        .transpose()?
        .unwrap_or_default();
    evidence.validate(&catalogs)?;
    let mut apps = Vec::new();
    for name in names {
        let catalog = &catalogs[&name];
        let baseline = &catalog.config.report.baseline;
        let baseline_records = catalog
            .entries
            .values()
            .filter(|entry| entry.platforms.contains_key(baseline))
            .count();
        let mut app = AppReport {
            catalog: name.clone(), baseline: baseline.clone(),
            behaviors: catalog.entries.len(), baseline_records,
            inventory_guidance: (baseline_records == 0).then(|| {
                if catalog.config.platforms.contains_key(baseline) {
                    format!("Inventory the {baseline} baseline with concordance inventory, then record its user-visible behaviors.")
                } else {
                    format!("Configure the baseline platform {baseline:?}, then inventory its user-visible behaviors.")
                }
            }),
            targets: Vec::new(),
        };
        let mut assessment = assess_targets(catalog, platforms)?;
        for platform in platforms {
            let rows = assessment
                .remove(platform)
                .ok_or("missing target assessment")?;
            let mut target = TargetReport::new(platform, catalog, rows);
            target.packaging = evidence
                .packaging
                .iter()
                .filter(|r| r.catalog == name && r.target == *platform)
                .cloned()
                .collect();
            target.deployment = evidence
                .deployment
                .iter()
                .filter(|r| r.catalog == name && r.target == *platform)
                .cloned()
                .collect();
            target.prerequisites = evidence
                .prerequisites
                .iter()
                .filter(|r| r.catalog == name && r.target == *platform)
                .cloned()
                .collect();
            app.targets.push(target);
        }
        apps.push(app);
    }
    Ok(Report { catalogs: apps })
}

fn status(value: &EvidenceStatus) -> &'static str {
    match value {
        EvidenceStatus::Confirmed => "confirmed",
        EvidenceStatus::Pending => "pending",
    }
}

impl Display for Report {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        for (i, app) in self.catalogs.iter().enumerate() {
            if i != 0 {
                writeln!(f)?;
            }
            writeln!(
                f,
                "{} — behaviors {}, baseline records ({}) {}",
                app.catalog, app.behaviors, app.baseline, app.baseline_records
            )?;
            if let Some(guidance) = &app.inventory_guidance {
                writeln!(f, "  {guidance}")?;
            }
            for target in &app.targets {
                writeln!(
                    f,
                    "  {} — {} implemented, {} independently verified, {} recorded, {} uncovered",
                    target.platform,
                    target.implemented,
                    target.independently_verified,
                    target.recorded,
                    target.uncovered
                )?;
                if !target.platform_configured {
                    writeln!(f, "    Add the platform root to catalog.toml before recording target evidence.")?;
                }
                for (label, records) in [
                    ("Packaged", &target.packaging),
                    ("Deployed", &target.deployment),
                ] {
                    if records.is_empty() {
                        writeln!(f, "    {label}: no receipt supplied")?;
                    }
                    for record in records {
                        writeln!(
                            f,
                            "    {label}: {} — {} ({})",
                            status(&record.status),
                            record.artifact,
                            record.release
                        )?;
                        for source in &record.evidence {
                            writeln!(f, "      {source}")?;
                        }
                    }
                }
                for row in &target.behaviors {
                    let verification = if row.verified {
                        ", independently verified"
                    } else {
                        ""
                    };
                    writeln!(
                        f,
                        "    {} [{}{}] {}",
                        row.id, row.status, verification, row.title
                    )?;
                    if let Some(gap) = &row.gap {
                        writeln!(f, "      {gap}")?;
                    }
                    if !row.blocked_by.is_empty() {
                        writeln!(f, "      Blocked by {}", row.blocked_by.join(", "))?;
                    }
                    for reference in &row.unresolved_evidence {
                        writeln!(f, "      Unresolved evidence: {reference}")?;
                    }
                    for warning in &row.warnings {
                        writeln!(f, "      Warning: {warning}")?;
                    }
                    for p in target.prerequisites.iter().filter(|p| p.behavior == row.id) {
                        writeln!(
                            f,
                            "      Prerequisite ({}): {} on {} grants {}",
                            status(&p.status),
                            p.provider_app,
                            p.provider_platform,
                            p.required_grant
                        )?;
                        for source in &p.evidence {
                            writeln!(f, "        {source}")?;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
