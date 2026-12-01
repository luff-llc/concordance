//! Move the original record bytes and detached signatures between operators.
use super::{load, problem};
use crate::project_record::{self, Record};
use crate::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

const FORMAT: &str = "typeset-record-archive/v1";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Archive {
    format: String,
    records: Vec<Entry>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    yaml: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    signature: Option<String>,
}

fn signature_text(value: &str) -> bool {
    let mut lines = value.trim_end().lines();
    lines.next() == Some("-----BEGIN SSH SIGNATURE-----")
        && lines.next_back() == Some("-----END SSH SIGNATURE-----")
        && lines.clone().next().is_some()
        && lines.all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b)))
}

fn bounded_file(root: &Path, path: &Path) -> Result<String> {
    let actual = path.canonicalize()?;
    if !actual.starts_with(root) || !actual.is_file() {
        return Err(format!("archive input outside the project: {}", path.display()).into());
    }
    Ok(fs::read_to_string(actual)?)
}

impl Archive {
    pub(super) fn collect(root: &Path) -> Result<Self> {
        let root = root.canonicalize()?;
        let set = load(&root)?;
        let paths = set.claims.keys().map(|id| ("claims",id))
            .chain(set.checks.keys().map(|id| ("checks",id)));
        let mut records = Vec::new();
        for (kind, id) in paths {
            let yaml = bounded_file(&root, &root.join(kind).join(format!("{id}.yaml")))?;
            let sig_path = root.join("signatures").join(format!("{id}.sig"));
            let signature = match fs::symlink_metadata(&sig_path) {
                Ok(_) => {
                    let text = bounded_file(&root, &sig_path)?;
                    if !signature_text(&text) { return Err(format!("invalid signature armor for {id}").into()); }
                    Some(text)
                }
                Err(e) if e.kind() == ErrorKind::NotFound => None,
                Err(e) => return Err(e.into()),
            };
            records.push(Entry {yaml, signature});
        }
        Ok(Self {format:FORMAT.to_owned(), records})
    }

    fn write_into(self, root: &Path) -> Result<()> {
        if self.format != FORMAT { return Err("unsupported archive format".into()); }
        let mut ids = BTreeSet::new();
        for entry in self.records {
            let record = project_record::parse(&entry.yaml).map_err(problem)?;
            let id = record.id().to_owned();
            if !ids.insert(id.clone()) { return Err(format!("duplicate record {id}").into()); }
            let kind = match record { Record::Claim(_) => "claims", Record::Check(_) => "checks" };
            let dir = root.join(kind);
            fs::create_dir_all(&dir)?;
            save(&dir.join(format!("{id}.yaml")), entry.yaml.as_bytes())?;
            if let Some(sig) = entry.signature {
                if !signature_text(&sig) { return Err(format!("invalid signature armor for {id}").into()); }
                let dir = root.join("signatures");
                fs::create_dir_all(&dir)?;
                save(&dir.join(format!("{id}.sig")), sig.as_bytes())?;
            }
        }
        load(root)?;
        Ok(())
    }
}

fn save(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = fs::File::create_new(path)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}

/// Stage beside the destination so publication is a single filesystem rename.
pub(super) fn restore(input: &Path, destination: &Path) -> Result<PathBuf> {
    let archive: Archive = serde_json::from_reader(fs::File::open(input)?)?;
    let parent = destination.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let parent = parent.canonicalize()?;
    let name = destination.file_name().ok_or("expected a new directory name")?;
    let destination = parent.join(name);
    let lock = fs::OpenOptions::new().create(true).truncate(false).read(true).write(true)
        .open(parent.join(".typeset-restore.lock"))?;
    lock.lock()?;
    match fs::symlink_metadata(&destination) {
        Ok(_) => return Err("restore requires a new destination directory".into()),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let stage = (0..).map(|n| parent.join(format!(".typeset-restore-{}-{n}", std::process::id())))
        .find_map(|p| match fs::create_dir(&p) {
            Ok(()) => Some(Ok(p)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => None,
            Err(e) => Some(Err(e)),
        }).ok_or("cannot allocate restore directory")??;
    let result = archive.write_into(&stage).and_then(|()| Ok(fs::rename(&stage, &destination)?));
    if result.is_err() { let _ = fs::remove_dir_all(&stage); }
    result?;
    Ok(destination)
}
