//! Executable acceptance chains stored beside a catalog.
use crate::{Catalog, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};

pub mod mutation;
mod record;
mod redaction;
pub use redaction::{diagnostic, redact};
pub mod runner;
mod transport;

type Map<T> = BTreeMap<String, T>;
#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Given {
    fixture: Option<PathBuf>,
    git: Option<Git>,
    clock: Option<String>,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Git {
    date: String,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chain {
    pub id: String,
    pub proves: Vec<String>,
    #[serde(default = "default_timeout")]
    timeout: u64,
    #[serde(default)]
    given: Given,
    steps: Vec<Step>,
    #[serde(skip)]
    file: PathBuf,
    #[serde(skip)]
    digest: String,
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    /// Deadline for this step in seconds, including MCP startup.
    timeout: Option<u64>,
    #[serde(rename = "do")]
    action: Option<String>,
    run: Option<Vec<String>>,
    edit: Option<Edit>,
    #[serde(rename = "with", default)]
    fields: Map<Value>,
    #[serde(default)]
    keep: Map<JsonPath>,
    #[serde(default)]
    expect: ExpectTemplate,
}
/// Write `content`, or replace the one occurrence of `replace` with `with`, in a
/// regular file inside the step's working directory.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    file: String,
    content: Option<String>,
    replace: Option<String>,
    with: Option<String>,
}
fn default_timeout() -> u64 {
    30
}
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Expect {
    result_file: Option<String>,
    exit: Option<i32>,
    ok: Option<bool>,
    refused: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    result: Option<Value>,
    stdout: Option<Text>,
    stderr: Option<Text>,
    #[serde(default)]
    unchanged: Vec<String>,
    #[serde(default)]
    remains_absent: Vec<String>,
}
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Text {
    contains: Option<String>,
    not_contains: Option<String>,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    exists: Option<bool>,
    contains: Option<String>,
}
static VARIABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{([a-zA-Z_][a-zA-Z_0-9]*)\}").expect("constant regex"));
// JSON path syntax is parsed during catalog loading. Captured data can supply a
// selector value, but never a key, index, or additional path segment.
#[derive(Debug, Deserialize)]
#[serde(try_from = "String")]
struct JsonPath(Vec<Segment>);

#[derive(Debug)]
enum Segment {
    Key(String),
    Index(usize),
    Select(String, Selector),
}

#[derive(Debug)]
enum Selector {
    Literal(Value),
    Variable(String),
}

static SEGMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\.([\w-]+)|\[([0-9]+)\]|\[([\w-]+)=)").expect("constant regex")
});

impl TryFrom<String> for JsonPath {
    type Error = &'static str;

    fn try_from(expr: String) -> std::result::Result<Self, Self::Error> {
        let mut tail = expr
            .strip_prefix('$')
            .ok_or("JSON path must start with $")?;
        let mut segments = Vec::new();
        while !tail.is_empty() {
            let c = SEGMENT.captures(tail).ok_or("invalid JSON path segment")?;
            tail = &tail[c[0].len()..];
            let segment = if let Some(key) = c.get(1) {
                Segment::Key(key.as_str().into())
            } else if let Some(index) = c.get(2) {
                Segment::Index(
                    index
                        .as_str()
                        .parse()
                        .map_err(|_| "invalid JSON path index")?,
                )
            } else {
                let selector = if tail.starts_with('"') {
                    let mut stream = serde_json::Deserializer::from_str(tail).into_iter::<String>();
                    let value = stream
                        .next()
                        .and_then(|v| v.ok())
                        .ok_or("invalid quoted selector")?;
                    tail = tail[stream.byte_offset()..]
                        .strip_prefix(']')
                        .ok_or("expected ]")?;
                    Selector::Literal(Value::String(value))
                } else {
                    let (value, rest) = tail.split_once(']').ok_or("expected ]")?;
                    tail = rest;
                    if value.is_empty() {
                        return Err("empty selector value");
                    }
                    if let Some(name) = variable_name(value) {
                        Selector::Variable(name.into())
                    } else {
                        if value.contains(['{', '}', '[']) {
                            return Err("use a whole variable or quote a literal selector value");
                        }
                        Selector::Literal(
                            serde_json::from_str(value)
                                .unwrap_or_else(|_| Value::String(value.into())),
                        )
                    }
                };
                Segment::Select(c[3].to_owned(), selector)
            };
            segments.push(segment);
        }
        Ok(Self(segments))
    }
}

impl JsonPath {
    fn lookup<'a>(
        &self,
        mut value: Option<&'a Value>,
        vars: &Map<Value>,
    ) -> Result<Option<&'a Value>> {
        for segment in &self.0 {
            value = match segment {
                Segment::Key(key) => value.and_then(|v| v.get(key)),
                Segment::Index(index) => value.and_then(|v| v.get(index)),
                Segment::Select(key, selector) => {
                    let needle = match selector {
                        Selector::Literal(v) => v,
                        Selector::Variable(name) => vars
                            .get(name)
                            .ok_or_else(|| format!("unknown variable {{{name}}}"))?,
                    };
                    let mut matches = value
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter(|row| row.get(key) == Some(needle));
                    let found = matches.next();
                    if matches.next().is_some() {
                        return Err("ambiguous JSON selector: multiple elements match".into());
                    }
                    found
                }
            };
        }
        Ok(value)
    }
}

#[derive(Debug, Default, Deserialize)]
struct ExpectTemplate {
    #[serde(default)]
    files: Map<Rules>,
    #[serde(flatten)]
    rules: Rules,
}

impl ExpectTemplate {
    fn get(&self, key: &str) -> Option<&Value> {
        self.rules.fields.get(key)
    }
}

#[derive(Debug, Default, Deserialize)]
struct Rules {
    #[serde(default, deserialize_with = "json_checks")]
    json: Vec<(JsonPath, Value)>,
    #[serde(flatten)]
    fields: serde_json::Map<String, Value>,
}

fn json_checks<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Vec<(JsonPath, Value)>, D::Error> {
    Map::<Value>::deserialize(d)?
        .into_iter()
        .map(|(expr, want)| {
            Ok((
                JsonPath::try_from(expr).map_err(serde::de::Error::custom)?,
                want,
            ))
        })
        .collect()
}

impl Rules {
    fn resolved_fields(&self, vars: &Map<Value>) -> Result<Value> {
        substitute(&Value::Object(self.fields.clone()), vars)
    }
    fn validate(&self, vars: &Map<Value>) -> Result<()> {
        self.resolved_fields(vars)?;
        for (path, want) in &self.json {
            path.lookup(None, vars)?;
            substitute(want, vars)?;
        }
        Ok(())
    }
}

fn plain(v: &Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string())
}
fn substitute(v: &Value, vars: &Map<Value>) -> Result<Value> {
    Ok(match v {
        Value::String(s) => {
            let mut out = String::new();
            let mut pos = 0;
            for c in VARIABLE.captures_iter(s) {
                let m = c.get(0).expect("whole match");
                let val = vars
                    .get(&c[1])
                    .ok_or_else(|| format!("unknown variable {{{}}}", &c[1]))?;
                if m.as_str() == s {
                    return Ok(val.clone());
                }
                out.push_str(&s[pos..m.start()]);
                out.push_str(&plain(val));
                pos = m.end();
            }
            out.push_str(&s[pos..]);
            Value::String(out)
        }
        Value::Array(a) => Value::Array(
            a.iter()
                .map(|v| substitute(v, vars))
                .collect::<Result<_>>()?,
        ),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| {
                    Ok((
                        plain(&substitute(&Value::String(k.clone()), vars)?),
                        substitute(v, vars)?,
                    ))
                })
                .collect::<Result<_>>()?,
        ),
        v => v.clone(),
    })
}
pub(crate) fn variable_name(text: &str) -> Option<&str> {
    let c = VARIABLE.captures(text)?;
    if c.get(0)?.as_str() != text {
        return None;
    }
    Some(c.get(1)?.as_str())
}
fn source_root(canonical_catalog: &Path) -> &Path {
    canonical_catalog
        .ancestors()
        .find(|p| p.join(".git").exists())
        .unwrap_or(canonical_catalog)
}

impl Chain {
    fn fixture_dir(&self, catalog: &Path) -> Result<Option<PathBuf>> {
        let Some(fixture) = &self.given.fixture else {
            return Ok(None);
        };
        if fixture.is_absolute() {
            return Err("given.fixture must be relative to the chain file".into());
        }
        let catalog = catalog.canonicalize()?;
        let root = source_root(&catalog);
        let parent = self
            .file
            .parent()
            .ok_or("missing chain directory")?
            .canonicalize()?;
        if !parent.starts_with(root)
            || parent
                .strip_prefix(root)?
                .components()
                .any(|part| part.as_os_str().eq_ignore_ascii_case(".git"))
        {
            return Err(
                "chain directory must be inside the repository, outside Git metadata".into(),
            );
        }
        let mut dir = parent;
        for part in fixture.components() {
            match part {
                std::path::Component::CurDir => continue,
                std::path::Component::Normal(name) if !name.eq_ignore_ascii_case(".git") => {
                    dir.push(name)
                }
                std::path::Component::ParentDir if dir != root => {
                    dir.pop();
                }
                _ => {
                    return Err(
                        "given.fixture must stay inside the repository, outside Git metadata"
                            .into(),
                    )
                }
            }
            if !fs::symlink_metadata(&dir)?.is_dir() {
                return Err("given.fixture must traverse ordinary directories".into());
            }
        }
        let dir = dir.canonicalize()?;
        if !dir.starts_with(root) || !dir.is_dir() {
            return Err("given.fixture must name a directory inside the repository".into());
        }
        Ok(Some(dir))
    }

    fn validate(&self, c: &Catalog) -> Result<()> {
        if !crate::schema::valid_record_id(&self.id)
            || self.steps.is_empty()
            || self.proves.is_empty()
        {
            return Err("chain requires id, proves and steps".into());
        }
        if self
            .given
            .git
            .as_ref()
            .is_some_and(|git| !crate::log::valid_timestamp(&git.date))
        {
            return Err("given.git.date must be a UTC timestamp (YYYY-MM-DDTHH:MM:SSZ)".into());
        }
        self.fixture_dir(&c.directory)?;
        if self
            .given
            .clock
            .as_deref()
            .is_some_and(|s| crate::tracker::calendar_day(s).is_none())
        {
            return Err("given.clock must be a calendar date".into());
        }
        for id in &self.proves {
            if !c.entries.contains_key(id) {
                return Err(format!("unknown entry {id}").into());
            }
        }
        let mut vars = Map::new();
        for s in &self.steps {
            if let Some(edit) = &s.edit {
                if s.action.is_some() || s.run.is_some() {
                    return Err("step requires one of do, run or edit".into());
                }
                if !s.keep.is_empty() || !s.fields.is_empty() {
                    return Err("edit steps take no with or keep".into());
                }
                if !s.expect.rules.json.is_empty()
                    || [
                        "exit",
                        "ok",
                        "refused",
                        "result",
                        "result_file",
                        "stdout",
                        "stderr",
                    ]
                    .iter()
                    .any(|k| s.expect.get(k).is_some())
                {
                    return Err("edit steps expect only files, unchanged or remains_absent".into());
                }
                if !matches!(
                    (&edit.content, &edit.replace, &edit.with),
                    (Some(_), None, None) | (None, Some(_), Some(_))
                ) {
                    return Err("edit requires content, or replace with with".into());
                }
                let path = Path::new(&edit.file);
                if path.components().any(|part| {
                    !matches!(
                        part,
                        std::path::Component::Normal(_) | std::path::Component::CurDir
                    )
                }) {
                    return Err("edit file must stay inside the working directory".into());
                }
                if path.file_name().is_none() {
                    return Err("edit file must name a file".into());
                }
                substitute(
                    &serde_json::json!([edit.file, edit.content, edit.replace, edit.with]),
                    &vars,
                )?;
            }
            match (&s.action, &s.run) {
                _ if s.edit.is_some() => {}
                (Some(id), None) => {
                    let control = c
                        .entries
                        .get(id)
                        .and_then(|e| e.control.as_ref())
                        .ok_or_else(|| format!("unknown control {id}"))?;
                    for key in s.fields.keys() {
                        if !control.inputs.iter().any(|f| &f.name == key) {
                            return Err(format!("{id}: unknown input {key}").into());
                        }
                    }
                    if s.expect.get("refused").is_some() {
                        let refusal = control.refusal.as_ref();
                        if control.argv.is_some() && refusal.is_none_or(|r| r.exit.is_empty()) {
                            return Err(format!("{id}: expects refused, but the control declares no refusal exit codes").into());
                        }
                        if control.tool.is_some() && refusal.and_then(|r| r.mcp.as_ref()).is_none()
                        {
                            return Err(format!("{id}: expects refused, but the control declares no MCP refusal marker").into());
                        }
                    }
                    for field in control.inputs.iter().filter(|f| f.required) {
                        if !s.fields.contains_key(&field.name) {
                            return Err(
                                format!("{id}: missing required input {}", field.name).into()
                            );
                        }
                    }
                }
                (None, Some(_)) if s.expect.get("refused").is_some() => {
                    return Err("refused applies only to do steps; use exit for run steps".into())
                }
                (None, Some(_)) => {}
                _ => return Err("step requires one of do, run or edit".into()),
            }
            substitute(&serde_json::json!([s.run, s.fields]), &vars)?;
            s.expect.rules.validate(&vars)?;
            for (name, rules) in &s.expect.files {
                substitute(&Value::String(name.clone()), &vars)?;
                rules.validate(&vars)?;
            }
            for p in s.keep.values() {
                p.lookup(None, &vars)?;
            }
            for name in s.keep.keys() {
                if variable_name(&format!("{{{name}}}")) != Some(name.as_str()) {
                    return Err(format!("invalid keep name {name}").into());
                }
                vars.insert(name.clone(), Value::String(name.clone()));
            }
        }
        Ok(())
    }
}
pub(crate) fn load(c: &Catalog) -> Result<Vec<Chain>> {
    let mut files = c
        .config
        .extra_chain_files
        .iter()
        .map(|name| relative(&c.directory, name))
        .collect::<Result<Vec<_>>>()?;
    let dir = c.directory.join("chains");
    if dir.try_exists()? {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("yaml" | "yml")
            ) {
                files.push(path);
            }
        }
    }
    files.sort();
    files.dedup();
    let mut chains = Vec::new();
    let mut ids = BTreeSet::new();
    for file in files {
        let bytes = fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let yaml: serde_yaml::Value =
            serde_yaml::from_slice(&bytes).map_err(|e| format!("{}: {e}", file.display()))?;
        if let Some(key) = crate::schema::non_string_key(&yaml) {
            return Err(format!("{}: expected string key, found {key:?}", file.display()).into());
        }
        let document = serde_json::to_value(yaml)?;
        crate::schema::validate_document(
            &document,
            include_str!("../../schema/chains.schema.json"),
        )
        .map_err(|e| format!("{}: {e}", file.display()))?;
        let rows: Vec<Chain> = serde_json::from_value(document)?;
        if rows.is_empty() {
            return Err(format!("{}: empty chain file", file.display()).into());
        }
        for mut row in rows {
            row.file = file.clone();
            row.validate(c)
                .map_err(|e| format!("{} ({}): {e}", file.display(), row.id))?;
            if !ids.insert(row.id.clone()) {
                return Err(format!("duplicate chain {}", row.id).into());
            }
            row.digest = format!("{:x}", Sha256::digest(&bytes));
            chains.push(row);
        }
    }
    Ok(chains)
}
pub fn coverage(c: &Catalog) -> Result<String> {
    let chains = &c.chains;
    let mut text = String::from("\n## Acceptance coverage\n\n");
    for (id, _) in c
        .entries
        .iter()
        .filter(|(_, entry)| entry.applies(&c.config.report.target))
    {
        let names: Vec<_> = chains
            .iter()
            .filter(|x| x.proves.contains(id))
            .map(|x| x.id.as_str())
            .collect();
        text.push_str(&format!(
            "- `{id}`: {}\n",
            if names.is_empty() {
                "acceptance prose only".into()
            } else {
                names.join(", ")
            }
        ));
    }
    Ok(text)
}

struct Temp(PathBuf, Option<fs::File>);
impl Temp {
    fn new() -> Result<Self> {
        Self::under(&std::env::temp_dir())
    }
    fn outside_source(catalog: &Path) -> Result<Self> {
        let catalog = catalog.canonicalize()?;
        let source = source_root(&catalog);
        let mut parent = match std::env::temp_dir().canonicalize() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                Path::new("/tmp").canonicalize()?
            }
            result => result?,
        };
        if parent.starts_with(source) {
            parent = Path::new("/tmp").canonicalize()?;
            if parent.starts_with(source) {
                return Err("no temporary directory outside the catalog source tree".into());
            }
        }
        Self::under(&parent)
    }
    fn under(parent: &Path) -> Result<Self> {
        use cap_primitives::fs::{create_dir, open_ambient_dir, DirOptions};
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(parent)?;
        let parent_dir = open_ambient_dir(parent, cap_fs_ext::ambient_authority())?;
        let mut options = DirOptions::new();
        #[cfg(unix)]
        {
            use cap_primitives::fs::DirBuilderExt;
            options.mode(0o700);
        }
        loop {
            let name = format!(
                "concordance-chain-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            );
            match create_dir(&parent_dir, Path::new(&name), &options) {
                Ok(()) => return Ok(Self(parent.join(name), Some(parent_dir))),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }

    fn remove(&mut self) -> std::io::Result<()> {
        use cap_primitives::fs::{remove_dir_all, stat, FollowSymlinks};
        use std::io::ErrorKind;
        let Some(parent) = &self.1 else {
            return Ok(());
        };
        let name = self.0.file_name().expect("Temp always has a name").as_ref();
        let result = match remove_dir_all(parent, name) {
            // A step may have removed its own directory. A missing entry
            // deeper in the tree does not establish that the root is gone.
            Err(error) if error.kind() == ErrorKind::NotFound => {
                match stat(parent, name, FollowSymlinks::No) {
                    Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
                    _ => Err(error),
                }
            }
            #[cfg(unix)]
            Err(error) if error.kind() == ErrorKind::PermissionDenied => {
                make_dirs_writable(parent, name)?;
                remove_dir_all(parent, name)
            }
            result => result,
        };
        if result.is_ok() {
            self.1 = None;
        }
        result
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = self.remove();
    }
}

#[cfg(unix)]
fn make_dirs_writable(parent: &fs::File, name: &Path) -> std::io::Result<()> {
    use cap_primitives::fs::{open_dir_nofollow, read_base_dir};
    use std::os::unix::fs::PermissionsExt;

    let dir = open_dir_nofollow(parent, name);
    #[cfg(target_vendor = "apple")]
    let dir = match dir {
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            restore_dir_access(parent, name)?;
            open_dir_nofollow(parent, name)
        }
        result => result,
    };
    let dir = dir?;
    let mut mode = dir.metadata()?.permissions();
    if mode.mode() & 0o700 != 0o700 {
        mode.set_mode(mode.mode() | 0o700);
        // On Linux the directory handle is O_PATH and cannot be fchmod'ed.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            use std::os::fd::AsRawFd;
            fs::set_permissions(format!("/proc/self/fd/{}", dir.as_raw_fd()), mode)?;
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        if dir.set_permissions(mode.clone()).is_err() {
            // Some directory handles only permit relative operations. Keep
            // the repair anchored to the same directory in that case.
            cap_primitives::fs::set_permissions(
                &dir,
                Path::new("."),
                cap_primitives::fs::Permissions::from_std(mode),
            )?;
        }
    }
    for entry in read_base_dir(&dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            make_dirs_writable(&dir, entry.file_name().as_ref())?;
        }
    }
    Ok(())
}

// Darwin refuses even a directory-only handle when the directory is mode 000.
// The trailing slash requires a directory and NOFOLLOW_ANY rejects symlinks
// throughout lookup. Both checks are made by the same syscall as chmod.
#[cfg(target_vendor = "apple")]
fn restore_dir_access(parent: &fs::File, name: &Path) -> std::io::Result<()> {
    use std::{ffi::CString, os::fd::AsRawFd, os::unix::ffi::OsStrExt};
    unsafe extern "C" {
        fn fchmodat(dir: i32, name: *const std::ffi::c_char, mode: u16, flags: i32) -> i32;
    }
    const AT_SYMLINK_NOFOLLOW_ANY: i32 = 0x0800;
    let name = CString::new([name.as_os_str().as_bytes(), b"/"].concat())?;
    // SAFETY: the open parent and the NUL-terminated single-entry path are live.
    if unsafe {
        fchmodat(
            parent.as_raw_fd(),
            name.as_ptr(),
            0o700,
            AT_SYMLINK_NOFOLLOW_ANY,
        )
    } == -1
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

// Walk the canonical source one directory handle at a time. A rename or
// symlink swap after validation cannot redirect the copy through a link.
fn copy_dir(src: &Path, dst: &Path) -> Result<()> {
    use cap_fs_ext::ambient_authority;
    use cap_primitives::fs::{open_ambient_dir, open_dir_nofollow};

    if dst.canonicalize()?.starts_with(src) {
        return Err("temporary directory is inside the source fixture".into());
    }
    let root = src.ancestors().last().ok_or("missing filesystem root")?;
    let mut dir = open_ambient_dir(root, ambient_authority())?;
    for part in src.strip_prefix(root)?.components() {
        dir = open_dir_nofollow(&dir, Path::new(part.as_os_str()))?;
    }
    copy_contents(&dir, dst)
}

fn copy_contents(src: &fs::File, dst: &Path) -> Result<()> {
    use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt, OpenOptionsSyncExt};
    use cap_primitives::fs::{open_dir_nofollow, read_base_dir, OpenOptions};

    for entry in read_base_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if name.eq_ignore_ascii_case(".git") {
            return Err("fixtures cannot contain Git metadata; use given.git".into());
        }
        let dest = dst.join(&name);
        let kind = entry.file_type()?;
        if kind.is_dir() {
            let dir = open_dir_nofollow(src, Path::new(&name))?;
            fs::create_dir(&dest)?;
            copy_contents(&dir, &dest)?;
        } else if kind.is_file() {
            let mut options = OpenOptions::new();
            options.read(true).follow(FollowSymlinks::No).nonblock(true);
            let mut file = entry.open_with(&options)?;
            let meta = file.metadata()?;
            if !meta.is_file() {
                return Err("unsupported fixture file type".into());
            }
            let mut output = fs::File::create_new(dest)?;
            std::io::copy(&mut file, &mut output)?;
            output.set_permissions(meta.permissions())?;
        } else {
            return Err("unsupported fixture file type".into());
        }
    }
    Ok(())
}
fn relative(root: &Path, name: &str) -> Result<PathBuf> {
    let mut dest = root.to_owned();
    for part in Path::new(name).components() {
        match part {
            std::path::Component::Normal(x) => dest.push(x),
            std::path::Component::CurDir => continue,
            _ => return Err("unsafe relative path".into()),
        }
        if dest.is_symlink() {
            return Err("symlink in relative path".into());
        }
    }
    Ok(dest)
}
