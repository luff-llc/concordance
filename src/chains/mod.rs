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
    #[serde(rename = "do")]
    action: Option<String>,
    run: Option<Vec<String>>,
    #[serde(rename = "with", default)]
    fields: Map<Value>,
    #[serde(default)]
    keep: Map<String>,
    #[serde(default = "empty_object")]
    expect: Value,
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
    #[serde(default)]
    json: Map<Value>,
    stdout: Option<Text>,
    stderr: Option<Text>,
    #[serde(default)]
    files: Map<File>,
    #[serde(default)]
    unchanged: Vec<String>,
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
    #[serde(default)]
    json: Map<Value>,
}
static VARIABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{([a-zA-Z_][a-zA-Z_0-9]*)\}").expect("constant regex"));
static SEGMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\.([\w-]+)|\[([0-9]+)\]|\[([\w-]+)=([^\]]+)\])").expect("constant regex")
});
fn plain(v: &Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string())
}
fn path<'a>(input: Option<&'a Value>, expr: &str) -> Result<Option<&'a Value>> {
    let mut value = input;
    let mut tail = expr
        .strip_prefix('$')
        .ok_or("JSON path must start with $")?;
    while !tail.is_empty() {
        let c = SEGMENT
            .captures(tail)
            .ok_or_else(|| format!("invalid JSON path {expr}"))?;
        value = if let Some(k) = c.get(1) {
            value.and_then(|v| v.get(k.as_str()))
        } else if let Some(i) = c.get(2) {
            let i = i.as_str().parse::<usize>()?;
            value.and_then(|v| v.get(i))
        } else {
            value.and_then(Value::as_array).and_then(|a| {
                a.iter()
                    .find(|x| x.get(&c[3]).is_some_and(|v| plain(v) == c[4]))
            })
        };
        tail = &tail[c[0].len()..];
    }
    Ok(value)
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
fn empty_object() -> Value {
    serde_json::json!({})
}
pub(crate) fn variable_name(text: &str) -> Option<&str> {
    let c = VARIABLE.captures(text)?;
    if c.get(0)?.as_str() != text {
        return None;
    }
    Some(c.get(1)?.as_str())
}
impl Chain {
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
        if self.given.fixture.as_ref().is_some_and(|p| p.is_absolute()) {
            return Err("given.fixture must be relative to the chain file".into());
        }
        for id in &self.proves {
            if !c.entries.contains_key(id) {
                return Err(format!("unknown entry {id}").into());
            }
        }
        let mut vars = Map::new();
        for s in &self.steps {
            match (&s.action, &s.run) {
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
                    if s.expect.get("refused").is_some()
                        && control.argv.is_some()
                        && control.refusal.is_none()
                    {
                        return Err(format!(
                            "{id}: expects refused, but the control declares no refusal exit codes"
                        )
                        .into());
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
                _ => return Err("step requires one of do or run".into()),
            }
            substitute(
                &serde_json::json!([s.run, s.fields, s.expect.get("unchanged")]),
                &vars,
            )?;
            for p in s.keep.values() {
                let resolved = substitute(&Value::String(p.clone()), &vars)?;
                path(None, &plain(&resolved))?;
            }
            for name in s.keep.keys() {
                if variable_name(&format!("{{{name}}}")) != Some(name.as_str()) {
                    return Err(format!("invalid keep name {name}").into());
                }
                vars.insert(name.clone(), Value::String(name.clone()));
            }
            let expect = substitute(&s.expect, &vars)?;
            let files = expect["files"]
                .as_object()
                .into_iter()
                .flat_map(|o| o.values());
            for checks in std::iter::once(&expect).chain(files) {
                if let Some(map) = checks["json"].as_object() {
                    for p in map.keys() {
                        path(None, p)?;
                    }
                }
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
            row.validate(c)
                .map_err(|e| format!("{} ({}): {e}", file.display(), row.id))?;
            if !ids.insert(row.id.clone()) {
                return Err(format!("duplicate chain {}", row.id).into());
            }
            row.file = file.clone();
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

struct Temp(PathBuf);
impl Temp {
    fn new() -> Result<Self> {
        Self::under(&std::env::temp_dir())
    }
    fn under(parent: &Path) -> Result<Self> {
        fs::create_dir_all(parent)?;
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        loop {
            let p = parent.join(format!(
                "concordance-chain-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&p) {
                Ok(()) => return Ok(Self(p)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn copy_dir(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for e in fs::read_dir(src)? {
        let e = e?;
        if e.file_name() == ".git" {
            return Err("fixtures cannot contain Git metadata; use given.git".into());
        }
        let dest = dst.join(e.file_name());
        let t = e.file_type()?;
        if t.is_dir() {
            copy_dir(&e.path(), &dest)?
        } else if t.is_file() {
            fs::copy(e.path(), dest)?;
        } else {
            return Err(format!("unsupported fixture file {}", e.path().display()).into());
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
            _ => return Err(format!("unsafe relative path {name}").into()),
        }
        if dest.is_symlink() {
            return Err(format!("symlink at {}", dest.display()).into());
        }
    }
    Ok(dest)
}
