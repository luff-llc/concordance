//! Optional rollout evidence, independent of catalog implementation status.
//!
//! A TOML file has `version = 1` and any number of `[[packaging]]`, `[[deployment]]`, and
//! `[[prerequisites]]` records. Packaging and deployment each name `catalog`, `target`,
//! `artifact`, `release`, `status = "pending" | "confirmed"`, and optional `evidence = [...]`.
//! A prerequisite names `catalog`, `target`, `behavior` (a stable catalog entry ID),
//! `provider_app`, `provider_platform`, `required_grant` (an opaque provider-owned label,
//! for example `reading.saved:read`), `status`, and optional `evidence`. Confirmed records
//! require evidence; pending records may omit it. Evidence is a supplied receipt or
//! provenance string; loading and validating this file make no HTTP calls and do not
//! independently prove the receipt. Neither a compiled artifact nor an implemented
//! catalog entry implies packaging, deployment, or a satisfied prerequisite.
//!
//! Load every named catalog before calling [`RolloutEvidence::validate`]. Validation checks
//! the whole reusable file, including records for unselected targets. Callers can then
//! filter records for one target without hiding typos elsewhere. A prerequisite may name
//! a known behavior whose target platform record has not been implemented yet.

use crate::{schema, Catalog, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

/// Packaging, deployment, and prerequisite states are separately asserted by their evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EvidenceStatus {
    Pending,
    Confirmed,
}

/// One named artifact and release, in either the packaging or deployment list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RolloutArtifact {
    pub catalog: String,
    pub target: String,
    pub artifact: String,
    pub release: String,
    pub status: EvidenceStatus,
    #[serde(default)]
    pub evidence: Vec<String>,
}

/// A cross-app dependency for one known behavior on one configured target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RolloutPrerequisite {
    pub catalog: String,
    pub target: String,
    pub behavior: String,
    pub provider_app: String,
    pub provider_platform: String,
    pub required_grant: String,
    pub status: EvidenceStatus,
    #[serde(default)]
    pub evidence: Vec<String>,
}

/// An optional TOML file. Its statements do not modify or derive catalog status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RolloutEvidence {
    pub version: u32,
    #[serde(default)]
    pub packaging: Vec<RolloutArtifact>,
    #[serde(default)]
    pub deployment: Vec<RolloutArtifact>,
    #[serde(default)]
    pub prerequisites: Vec<RolloutPrerequisite>,
}

impl Default for RolloutEvidence {
    fn default() -> Self {
        Self {
            version: 1,
            packaging: Vec::new(),
            deployment: Vec::new(),
            prerequisites: Vec::new(),
        }
    }
}

impl RolloutEvidence {
    /// Parse one TOML file. Use `validate` with the named catalogs before reporting it.
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let text =
            fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
        toml::from_str(&text).map_err(|error| format!("{}: {error}", path.display()).into())
    }

    /// Check all records against every named catalog, including targets not selected for a report.
    pub fn validate(&self, catalogs: &BTreeMap<String, Catalog>) -> Result<()> {
        if self.version != 1 {
            return Err(format!(
                "rollout evidence version {} is unsupported; expected 1",
                self.version
            )
            .into());
        }
        for (stage, records) in [
            ("packaging", &self.packaging),
            ("deployment", &self.deployment),
        ] {
            let mut seen = BTreeSet::new();
            for (index, record) in records.iter().enumerate() {
                let at = format!("{stage}[{index}]");
                check_binding(catalogs, &record.catalog, &record.target, &at)?;
                check_name(&record.artifact, "artifact", &at)?;
                check_name(&record.release, "release", &at)?;
                check_evidence(record.status, &record.evidence, &at)?;
                let key = (
                    &record.catalog,
                    &record.target,
                    &record.artifact,
                    &record.release,
                );
                if !seen.insert(key) {
                    return Err(format!(
                        "{at}: duplicate {stage} artifact/release for this catalog and target"
                    )
                    .into());
                }
            }
        }
        let mut requirements = BTreeSet::new();
        for (index, record) in self.prerequisites.iter().enumerate() {
            let at = format!("prerequisites[{index}]");
            let catalog = check_binding(catalogs, &record.catalog, &record.target, &at)?;
            if !schema::valid_id(&record.behavior)
                || !catalog.entries.contains_key(&record.behavior)
            {
                return Err(format!(
                    "{at}: unknown behavior {:?} in catalog {:?}",
                    record.behavior, record.catalog
                )
                .into());
            }
            if !schema::valid_slug(&record.provider_app)
                || !schema::valid_slug(&record.provider_platform)
            {
                return Err(format!(
                    "{at}: provider_app and provider_platform must be lowercase slugs"
                )
                .into());
            }
            if record.required_grant.trim().is_empty()
                || record.required_grant.trim() != record.required_grant
            {
                return Err(format!("{at}: required_grant must be nonblank, trimmed text").into());
            }
            check_evidence(record.status, &record.evidence, &at)?;
            let key = (
                &record.catalog,
                &record.target,
                &record.behavior,
                &record.provider_app,
                &record.provider_platform,
                &record.required_grant,
            );
            if !requirements.insert(key) {
                return Err(format!(
                    "{at}: duplicate prerequisite for this behavior, provider, and grant"
                )
                .into());
            }
        }
        Ok(())
    }
}

fn check_binding<'a>(
    catalogs: &'a BTreeMap<String, Catalog>,
    name: &str,
    target: &str,
    at: &str,
) -> Result<&'a Catalog> {
    let catalog = catalogs
        .get(name)
        .ok_or_else(|| format!("{at}: unknown catalog {name:?}; load every named catalog"))?;
    if !catalog.config.platforms.contains_key(target) {
        return Err(format!("{at}: unknown target {target:?} in catalog {name:?}").into());
    }
    Ok(catalog)
}

fn check_name(value: &str, field: &str, at: &str) -> Result<()> {
    if !schema::names_evidence(value) || value.trim() != value {
        return Err(format!("{at}: {field} must be a nonblank, trimmed name").into());
    }
    Ok(())
}

fn check_evidence(status: EvidenceStatus, evidence: &[String], at: &str) -> Result<()> {
    if status == EvidenceStatus::Confirmed && evidence.is_empty() {
        return Err(format!("{at}: confirmed requires evidence").into());
    }
    let mut seen = BTreeSet::new();
    for item in evidence {
        if !schema::names_evidence(item) || item.trim() != item {
            return Err(format!("{at}: evidence must be nonblank and trimmed").into());
        }
        if !seen.insert(item) {
            return Err(format!("{at}: duplicate evidence {item:?}").into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalogs() -> BTreeMap<String, Catalog> {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        BTreeMap::from([(
            "reader".into(),
            Catalog::load(directory).expect("fixture catalog"),
        )])
    }

    fn evidence_fixture() -> RolloutEvidence {
        toml::from_str(
            r#"
version = 1

[[packaging]]
catalog = "reader"
target = "ios"
artifact = "reader-app"
release = "1.2"
status = "confirmed"
evidence = ["archive hash abc"]

[[deployment]]
catalog = "reader"
target = "ios"
artifact = "reader-app"
release = "1.2"
status = "pending"

[[prerequisites]]
catalog = "reader"
target = "ios"
behavior = "reader.open-book"
provider_app = "library"
provider_platform = "ios"
required_grant = "reading.saved:read"
status = "pending"

[[prerequisites]]
catalog = "reader"
target = "android"
behavior = "reader.open-book"
provider_app = "library"
provider_platform = "android"
required_grant = "reading.saved:read"
status = "confirmed"
evidence = ["approved member grant abc"]
"#,
        )
        .expect("rollout TOML")
    }

    #[test]
    fn packaging_deployment_and_pending_prerequisite_stay_separate() {
        let file = evidence_fixture();
        assert_eq!(RolloutEvidence::default().version, 1);
        RolloutEvidence::default()
            .validate(&catalogs())
            .expect("optional evidence may be empty");
        file.validate(&catalogs()).expect("valid complete file");
        assert_eq!(file.packaging.len(), 1);
        assert_eq!(file.packaging[0].status, EvidenceStatus::Confirmed);
        assert_eq!(file.deployment.len(), 1);
        assert_eq!(file.deployment[0].status, EvidenceStatus::Pending);
        assert_eq!(file.prerequisites.len(), 2);
        assert_eq!(file.prerequisites[0].status, EvidenceStatus::Pending);
        assert!(file.prerequisites[0].evidence.is_empty());
    }

    #[test]
    fn unselected_records_are_still_checked_against_loaded_catalogs() {
        let mut file = evidence_fixture();
        file.prerequisites[1].catalog = "raeder".into();
        assert!(file
            .validate(&catalogs())
            .expect_err("unknown catalog")
            .to_string()
            .contains("unknown catalog"));
        let mut file = evidence_fixture();
        file.prerequisites[1].target = "andriod".into();
        assert!(file
            .validate(&catalogs())
            .expect_err("unknown target")
            .to_string()
            .contains("unknown target"));
        let mut file = evidence_fixture();
        file.prerequisites[1].behavior = "reader.open-bok".into();
        assert!(file
            .validate(&catalogs())
            .expect_err("unknown behavior")
            .to_string()
            .contains("unknown behavior"));

        let mut catalogs = catalogs();
        catalogs
            .get_mut("reader")
            .expect("reader")
            .entries
            .get_mut("reader.open-book")
            .expect("behavior")
            .platforms
            .remove("android");
        evidence_fixture()
            .validate(&catalogs)
            .expect("known behavior can precede its target record");
    }

    #[test]
    fn confirmation_and_duplicate_evidence_need_distinct_proof() {
        let mut file = evidence_fixture();
        file.packaging[0].evidence.clear();
        assert!(file
            .validate(&catalogs())
            .expect_err("missing proof")
            .to_string()
            .contains("confirmed requires evidence"));
        let mut file = evidence_fixture();
        file.packaging[0].evidence.push("archive hash abc".into());
        assert!(file
            .validate(&catalogs())
            .expect_err("repeated proof")
            .to_string()
            .contains("duplicate evidence"));
        let mut file = evidence_fixture();
        file.deployment.push(file.deployment[0].clone());
        assert!(file
            .validate(&catalogs())
            .expect_err("repeated deployment")
            .to_string()
            .contains("duplicate deployment"));
        let mut file = evidence_fixture();
        file.prerequisites[0].required_grant = "reading.saved:propose".into();
        file.validate(&catalogs())
            .expect("provider-owned grant name");
    }
}
