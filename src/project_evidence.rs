//! Verify the bytes cited by a project record in an explicitly selected record checkout.
use crate::project_record::{parse, Evidence, EvidenceKind, Record};
use crate::{safe_relative, split_anchor, Result};
use cap_fs_ext::{ambient_authority, FollowSymlinks, OpenOptionsFollowExt, OpenOptionsSyncExt};
use cap_primitives::fs::{open, open_ambient_dir, open_dir_nofollow, OpenOptions};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{self, Read};
use std::path::{Component, Path};

pub const MAX_ATTACHMENT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_RECORD_BYTES: u64 = 1024 * 1024;

/// An open directory containing records and attachments. The subject revision is record data.
pub struct RecordCheckout(File);

#[derive(Debug, PartialEq, Eq)]
pub enum EvidenceStatus {
    Matched { bytes: u64 },
    Unresolved(&'static str),
    Rejected(String),
}

#[derive(Debug)]
pub struct Finding<'a> {
    pub location: String,
    pub evidence: &'a Evidence,
    pub status: EvidenceStatus,
}

impl RecordCheckout {
    /// The checkout's parent folders are resolved as the operating system names them,
    /// so a checkout under a linked folder (`/tmp` and `$TMPDIR` on macOS) opens. The
    /// checkout itself must not be a link, and nothing inside it is followed.
    pub fn open(path: &Path) -> Result<Self> {
        let path = std::path::absolute(path)?;
        // Every folder named before a later component must be a folder. Some systems'
        // realpath quietly resolves `file/..` to the file's parent; the walk did not.
        let mut prefix = std::path::PathBuf::new();
        let mut components = path.components().peekable();
        while let Some(part) = components.next() {
            prefix.push(part);
            if matches!(part, Component::Normal(_))
                && components.peek().is_some()
                && !std::fs::metadata(&prefix)?.is_dir()
            {
                return Err(format!("{} is not a folder", prefix.display()).into());
            }
        }
        // A path ending in `..` or naming the root has no final name to check for a link;
        // resolve it whole and open the result.
        let (parent, last) = match path.components().next_back() {
            Some(Component::Normal(name)) => (
                path.parent()
                    .ok_or("invalid checkout path")?
                    .canonicalize()?,
                Some(name.to_owned()),
            ),
            _ => (path.canonicalize()?, None),
        };
        let root = parent.ancestors().last().ok_or("missing filesystem root")?;
        let mut dir = open_ambient_dir(root, ambient_authority())?;
        for part in parent.strip_prefix(root)?.components() {
            dir = match part {
                Component::Normal(name) => open_dir_nofollow(&dir, Path::new(name))?,
                _ => return Err("invalid checkout path".into()),
            };
        }
        let Some(last) = last else {
            return Ok(Self(dir));
        };
        let named = parent.join(&last);
        let dir = match open_dir_nofollow(&dir, Path::new(&last)) {
            Ok(dir) => dir,
            Err(_) if std::fs::symlink_metadata(&named).is_ok_and(|m| m.is_symlink()) => {
                return Err(format!(
                    "checkout {} is a symbolic link; pass the folder it points to",
                    path.display()
                )
                .into())
            }
            Err(error) => return Err(error.into()),
        };
        Ok(Self(dir))
    }

    // Open one component per directory handle so a link swap cannot redirect a later open.
    fn file(&self, path: &str, limit: u64) -> Result<File> {
        if !safe_relative(path, false) || path.ends_with('/') {
            return Err("expected a repository-relative file path".into());
        }
        let path = Path::new(path);
        let mut dir = self.0.try_clone()?;
        if let Some(parent) = path.parent() {
            for part in parent.components() {
                dir = open_dir_nofollow(&dir, Path::new(part.as_os_str()))?;
            }
        }
        let mut options = OpenOptions::new();
        options.read(true).follow(FollowSymlinks::No).nonblock(true);
        let name = path.file_name().ok_or("missing file name")?;
        let file = open(&dir, Path::new(name), &options)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err("expected a regular file".into());
        }
        if metadata.len() > limit {
            return Err(format!("file exceeds {limit} bytes").into());
        }
        Ok(file)
    }

    /// Parse a bounded UTF-8 record using the project-record schema.
    pub fn load_record(&self, path: &str) -> Result<Record> {
        let mut text = String::new();
        self.file(path, MAX_RECORD_BYTES)?
            .take(MAX_RECORD_BYTES + 1)
            .read_to_string(&mut text)?;
        if text.len() as u64 > MAX_RECORD_BYTES {
            return Err("record exceeds size limit".into());
        }
        parse(&text).map_err(|problems| problems.join("\n").into())
    }

    fn status(&self, evidence: &Evidence) -> Result<EvidenceStatus> {
        match evidence.kind {
            EvidenceKind::Url => return Ok(EvidenceStatus::Unresolved("external reference")),
            EvidenceKind::CatalogVerification | EvidenceKind::TrackerFact => {
                return Ok(EvidenceStatus::Unresolved("structured receipt"));
            }
            EvidenceKind::File | EvidenceKind::UiReview => {}
        }
        let (path, _) = split_anchor(&evidence.reference);
        let file = self.file(path, MAX_ATTACHMENT_BYTES)?;
        let Some(expected) = &evidence.sha256 else {
            return Ok(EvidenceStatus::Unresolved("no retained SHA-256"));
        };
        let mut hash = Sha256::new();
        let bytes = io::copy(&mut file.take(MAX_ATTACHMENT_BYTES + 1), &mut hash)?;
        if bytes > MAX_ATTACHMENT_BYTES {
            return Err("attachment exceeds size limit".into());
        }
        let actual = format!("{:x}", hash.finalize());
        if actual != *expected {
            return Err(format!("SHA-256 mismatch, observed {actual}").into());
        }
        Ok(EvidenceStatus::Matched { bytes })
    }

    /// Inspect every citation, including those on a failed or skipped unit or step.
    pub fn verify<'a>(&self, record: &'a Record) -> Vec<Finding<'a>> {
        let mut findings = Vec::new();
        let mut inspect = |location: &str, evidence: &'a [Evidence]| {
            for (index, item) in evidence.iter().enumerate() {
                findings.push(Finding {
                    location: format!("{location}[{index}]"),
                    evidence: item,
                    status: self
                        .status(item)
                        .unwrap_or_else(|e| EvidenceStatus::Rejected(e.to_string())),
                });
            }
        };
        match record {
            Record::Claim(claim) => inspect("sources", &claim.sources),
            Record::Check(check) => {
                for unit in &check.units {
                    inspect(&format!("{}.evidence", unit.unit), &unit.evidence);
                    for (i, step) in unit.steps.iter().enumerate() {
                        inspect(
                            &format!("{}.steps[{i}].evidence", unit.unit),
                            &step.evidence,
                        );
                    }
                }
            }
        }
        findings
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn fixture(case: &str) -> Result<RecordCheckout> {
        RecordCheckout::open(&Path::new("examples/project-evidence").join(case))
    }

    #[test]
    fn checks_each_citation_against_the_selected_checkout() -> Result<()> {
        let pinned = fixture("pinned")?;
        let record = pinned.load_record("check.yaml")?;
        let findings = pinned.verify(&record);
        assert_eq!(findings.len(), 3);
        assert!(matches!(findings[0].status, EvidenceStatus::Unresolved(_)));
        assert!(matches!(findings[1].status, EvidenceStatus::Unresolved(_)));
        assert!(findings[1].evidence.reference.starts_with("ni:"));
        assert_eq!(findings[2].location, "sample-output.steps[0].evidence[0]");
        assert_eq!(findings[2].status, EvidenceStatus::Matched { bytes: 35 });
        assert!(matches!(&fixture("changed")?.verify(&record)[2].status,
            EvidenceStatus::Rejected(reason) if reason.contains("SHA-256 mismatch")));
        Ok(())
    }

    #[test]
    fn hashes_whole_ui_review_files_and_preserves_unpinned_sources() -> Result<()> {
        let checkout = fixture("pinned")?;
        let mut record =
            parse(include_str!("../examples/records/claim.yaml")).expect("valid claim");
        let Record::Claim(claim) = &mut record else {
            panic!("expected a claim")
        };
        let evidence = &mut claim.sources[0];
        evidence.kind = EvidenceKind::UiReview;
        evidence.reference = "attachments/summary.txt#Sample".into();
        assert!(matches!(
            checkout.status(evidence)?,
            EvidenceStatus::Unresolved(_)
        ));
        evidence.sha256 = Some(format!(
            "{:x}",
            Sha256::digest(b"Example output: 3 samples checked.\n")
        ));
        assert_eq!(
            checkout.verify(&record)[0].status,
            EvidenceStatus::Matched { bytes: 35 }
        );
        Ok(())
    }

    #[test]
    fn refuses_outside_missing_and_non_file_references() -> Result<()> {
        let checkout = fixture("pinned")?;
        for path in [
            "../changed/check.yaml",
            "/check.yaml",
            "attachments/../check.yaml",
            "C:/check.yaml",
            r"..\check.yaml",
            "attachments",
            "absent",
        ] {
            assert!(checkout.file(path, MAX_ATTACHMENT_BYTES).is_err(), "{path}");
        }
        let path = "attachments/summary.txt";
        assert!(checkout.file(path, 35).is_ok());
        assert!(checkout.file(path, 34).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn refuses_links_at_every_depth_and_named_pipes() -> Result<()> {
        use std::os::unix::fs::symlink;
        let path = std::env::temp_dir()
            .canonicalize()?
            .join(format!("concordance-evidence-{}", std::process::id()));
        fs::create_dir(&path)?;
        let fixture = Path::new("examples/project-evidence/pinned").canonicalize()?;
        symlink(&fixture, path.join("linked"))?;
        symlink(fixture.join("check.yaml"), path.join("check.yaml"))?;
        let checkout = RecordCheckout::open(&path)?;
        assert!(RecordCheckout::open(&path.join("linked")).is_err());
        // A linked parent folder is resolved; only the checkout itself must not be a link.
        let parent_link = path.with_extension("parent-link");
        symlink(
            fixture.parent().ok_or("fixture has no parent")?,
            &parent_link,
        )?;
        let through = RecordCheckout::open(&parent_link.join("pinned"));
        fs::remove_file(&parent_link)?;
        assert!(through?.load_record("check.yaml").is_ok());
        // A trailing slash on a linked checkout still names the link.
        let slash = RecordCheckout::open(Path::new(&format!("{}/", path.join("linked").display())));
        assert!(slash.is_err_and(|e| e.to_string().contains("symbolic link")));
        // `..` and the root resolve as before.
        assert!(RecordCheckout::open(&fixture.join("attachments/..")).is_ok());
        assert!(RecordCheckout::open(Path::new("/")).is_ok());
        // A path through a file, or a link to one, and back up is not a checkout.
        assert!(RecordCheckout::open(&fixture.join("check.yaml/..")).is_err());
        assert!(RecordCheckout::open(&path.join("check.yaml/..")).is_err());
        assert!(checkout.load_record("linked/check.yaml").is_err());
        assert!(checkout.load_record("check.yaml").is_err());
        let fifo = path.join("pipe");
        assert!(std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()?
            .success());
        assert!(checkout.file("pipe", MAX_ATTACHMENT_BYTES).is_err());
        fs::remove_dir_all(path)?;
        Ok(())
    }
}
