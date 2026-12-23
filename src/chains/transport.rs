use super::*;
use crate::controls::{Argument, Control};
use serde_json::json;
use std::{io::Read, process::Command, time::Instant};
mod process;
use process::Process;

#[derive(Serialize)]
pub(super) struct Observation {
    pub result: Value,
    pub exit: Option<i32>,
    pub ok: bool,
    pub refused: bool,
    pub stdout: String,
    pub stderr: String,
}
const SYSTEM_PATH: &str = "/usr/bin:/bin";
const DEPTH: &str = "CONCORDANCE_CHAIN_DEPTH";

fn depth() -> Result<u32> {
    match std::env::var(DEPTH) {
        Ok(value) => value
            .parse()
            .map_err(|_| "invalid chain nesting depth".into()),
        Err(std::env::VarError::NotPresent) => Ok(0),
        Err(_) => Err("invalid chain nesting depth".into()),
    }
}

pub(super) fn check_depth() -> Result<()> {
    if depth()? > 4 {
        return Err("chain nesting limit exceeded (4)".into());
    }
    Ok(())
}

fn executable(path: &Path) -> bool {
    let Ok(info) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if info.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    info.is_file()
}

/// Resolve explicit caller tool names once, before changing working directory.
/// Preserve the path to a venv's executable; canonicalizing its symlink selects
/// the base interpreter instead.
pub(super) fn resolve_executable(name: &str) -> Result<PathBuf> {
    let path = Path::new(name);
    if path.components().count() > 1 {
        return Ok(std::path::absolute(path)?);
    }
    let resolved = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|dir| dir.join(path))
        .find(|p| executable(p))
        .ok_or("named executable was not found")?;
    Ok(std::path::absolute(resolved)?)
}

enum Shebang {
    Native(PathBuf),
    Env {
        interpreter: PathBuf,
        args: Vec<String>,
    },
    OtherEnv,
}

impl Shebang {
    fn interpreter(&self) -> Option<&Path> {
        match self {
            Self::Native(path)
            | Self::Env {
                interpreter: path, ..
            } => Some(path),
            Self::OtherEnv => None,
        }
    }
}

fn shebang(exe: &Path) -> Result<Option<Shebang>> {
    use cap_fs_ext::{ambient_authority, OpenOptionsSyncExt};
    use cap_primitives::fs::{open_ambient, OpenOptions};
    let mut file = open_ambient(
        exe,
        OpenOptions::new().read(true).nonblock(true),
        ambient_authority(),
    )?;
    if !file.metadata()?.is_file() {
        return Err("executable must be an ordinary file".into());
    }
    let mut prefix = [0; 2];
    if file.read(&mut prefix)? != 2 || &prefix != b"#!" {
        return Ok(None);
    }
    use std::io::BufRead;
    let mut line = Vec::new();
    std::io::BufReader::new(file.take(4096)).read_until(b'\n', &mut line)?;
    let mut words = std::str::from_utf8(&line)?.split_ascii_whitespace();
    let name = words.next().ok_or("missing script interpreter")?;
    if name != "/usr/bin/env" {
        return Ok(Some(Shebang::Native(PathBuf::from(name))));
    }
    let Some(mut name) = words.next() else {
        return Ok(Some(Shebang::OtherEnv));
    };
    let split = name == "-S";
    if split {
        let Some(interpreter) = words.next() else {
            return Ok(Some(Shebang::OtherEnv));
        };
        name = interpreter;
    }
    let args: Vec<String> = words.map(str::to_owned).collect();
    let simple = |word: &str| {
        word.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-./=:+".contains(c))
    };
    if name.starts_with('-')
        || name.contains(['/', '='])
        || !simple(name)
        || (!split && !args.is_empty())
        || args.iter().any(|a| !simple(a))
    {
        // Preserve env's native parser (quoting, assignments and options) for
        // ordinary runs. A durable record requires an identifiable interpreter.
        return Ok(Some(Shebang::OtherEnv));
    }
    // uv run supplies an explicitly selected Python environment. Use just its
    // interpreter, without carrying the caller's PATH or Python configuration.
    let venv = std::env::var_os("VIRTUAL_ENV")
        .map(PathBuf::from)
        .filter(|d| d.is_absolute() && d.join("pyvenv.cfg").is_file() && name.starts_with("python"))
        .map(|d| d.join("bin").join(name))
        .filter(|p| executable(p));
    let interp = venv.or_else(|| {
        std::env::split_paths(SYSTEM_PATH)
            .map(|d| d.join(name))
            .find(|p| executable(p))
    });
    Ok(Some(Shebang::Env {
        interpreter: match interp {
            Some(path) => path,
            None => resolve_executable(name)?,
        },
        args,
    }))
}

pub(super) fn interpreter(exe: &Path) -> Result<Option<PathBuf>> {
    shebang(exe)?
        .map(|s| {
            s.interpreter()
                .filter(|path| path.is_absolute())
                .map(Path::to_owned)
                .ok_or_else(|| "cannot identify interpreter for recorded env shebang".into())
        })
        .transpose()
}

/// Launch an env shebang with the interpreter whose digest the recorder takes.
pub(super) fn executable_command(path: &Path) -> Result<(Command, Option<PathBuf>)> {
    let script = shebang(path)?;
    let cmd = if let Some(Shebang::Env { interpreter, args }) = &script {
        if !executable(path) {
            return Err("script is not executable".into());
        }
        let mut cmd = Command::new(interpreter);
        cmd.args(args).arg(path);
        cmd
    } else {
        Command::new(path)
    };
    let interpreter = script
        .as_ref()
        .and_then(Shebang::interpreter)
        .map(Path::to_owned);
    Ok((cmd, interpreter))
}

pub(super) fn command(
    exe: &str,
    args: &[String],
    cwd: &Path,
    clock: Option<&str>,
) -> Result<Command> {
    let path = resolve_executable(exe)?;
    let (mut cmd, interpreter) = executable_command(&path)?;
    let mut dirs: Vec<_> = std::env::split_paths(SYSTEM_PATH).collect();
    // Nested Concordance runs and fixture tools may need Git on hosts where
    // it lives outside the system path. Keep the rest of the caller's PATH out.
    let fallback_git = if dirs.iter().any(|dir| executable(&dir.join("git"))) {
        None
    } else {
        resolve_executable("git").ok()
    };
    for dir in [
        path.parent(),
        interpreter.as_deref().and_then(Path::parent),
        fallback_git.as_deref().and_then(Path::parent),
    ]
    .into_iter()
    .flatten()
    {
        if dir.is_absolute() && !dirs.iter().any(|d| d == dir) {
            dirs.push(dir.to_owned());
        }
    }
    let depth = depth()?;
    let inherited_clock = if depth > 0 {
        crate::continuous::clock_date()
    } else {
        None
    };
    cmd.args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", std::env::join_paths(dirs)?)
        .env("LC_ALL", "C")
        .env("TZ", "UTC")
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .env("PYTHONNOUSERSITE", "1")
        .env(DEPTH, depth.saturating_add(1).to_string())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CEILING_DIRECTORIES", cwd.parent().unwrap_or(cwd));
    if let Some(today) = clock.or(inherited_clock.as_deref()) {
        cmd.env("CONCORDANCE_TODAY", today);
    }
    Ok(cmd)
}

pub(super) fn cli(
    cmd: Command,
    input: Option<&Value>,
    refusal: Option<&[i32]>,
    deadline: Instant,
) -> Result<Observation> {
    Process::run(cmd, |mut child| {
        if let Some(input) = input {
            child.send(&serde_json::to_vec(input)?, deadline)?;
        }
        let status = child.wait(deadline)?;
        let stdout = String::from_utf8_lossy(&child.stdout).into_owned();
        let ok = status.success();
        let result = serde_json::from_str(&stdout)
            .unwrap_or_else(|_| Value::String(stdout.trim_end_matches('\n').into()));
        Ok(Observation {
            ok,
            refused: !ok
                && status
                    .code()
                    .is_some_and(|code| refusal.is_some_and(|codes| codes.contains(&code))),
            exit: status.code(),
            result,
            stdout,
            stderr: String::from_utf8_lossy(&child.stderr).into_owned(),
        })
    })
}
fn parameter(value: &Value, fields: &Map<Value>) -> Option<Value> {
    match value {
        Value::Object(obj) if obj.contains_key("$input") => fields
            .get(obj["$input"].as_str()?)
            .or_else(|| obj.get("default"))
            .cloned(),
        Value::Object(obj) => Some(Value::Object(
            obj.iter()
                .filter_map(|(k, v)| Some((k.clone(), parameter(v, fields)?)))
                .collect(),
        )),
        Value::Array(a) => Some(Value::Array(
            a.iter()
                .map(|v| parameter(v, fields))
                .collect::<Option<_>>()?,
        )),
        v => Some(v.clone()),
    }
}
pub(super) fn parameters(control: &Control, fields: &Map<Value>) -> Value {
    control
        .arguments
        .as_ref()
        .and_then(|o| parameter(&Value::Object(o.clone()), fields))
        .unwrap_or_else(|| json!(fields))
}
pub(super) fn argv(control: &Control, fields: &Map<Value>) -> Result<Vec<String>> {
    control
        .argv
        .as_ref()
        .ok_or("control has no CLI binding")?
        .iter()
        .map(|a| match a {
            Argument::Literal(s) => Ok(vec![s.clone()]),
            Argument::Shared { .. } => Ok(vec![control.tool.clone().ok_or("missing tool")?]),
            Argument::Field { input } => fields
                .get(input)
                .map(|v| vec![plain(v)])
                .ok_or_else(|| format!("missing input {input}").into()),
            // Validation requires every required input, so an absent one is optional.
            Argument::Flag { flag, input } => Ok(fields
                .get(input)
                .map(|v| vec![flag.clone(), plain(v)])
                .unwrap_or_default()),
        })
        .collect::<Result<Vec<_>>>()
        .map(|words| words.concat())
}
pub(super) struct Mcp {
    process: Process,
    next: u64,
    deadline: Instant,
}
impl Mcp {
    pub fn invoke(
        cmd: Command,
        name: &str,
        args: Value,
        deadline: Instant,
        marker: Option<&serde_json::Map<String, Value>>,
    ) -> Result<Observation> {
        Process::run(cmd, |process| {
            let mut m = Self {
                process,
                next: 1,
                deadline,
            };
            m.initialize()?;
            m.call(name, args, marker)
        })
    }

    fn initialize(&mut self) -> Result<()> {
        let result = self.request("initialize", json!({"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"concordance","version":env!("CARGO_PKG_VERSION")}}))?;
        if result
            .get("protocolVersion")
            .and_then(Value::as_str)
            .is_none()
        {
            return Err("invalid MCP initialization".into());
        }
        self.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
    }
    fn send(&mut self, msg: Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(&msg)?;
        bytes.push(b'\n');
        self.process.send(&bytes, self.deadline)
    }
    fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next;
        self.next += 1;
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        loop {
            let line = self.process.line(self.deadline)?;
            let msg: Value =
                serde_json::from_slice(&line).map_err(|_| "invalid JSON-RPC message")?;
            if msg["jsonrpc"] != "2.0" {
                return Err("invalid JSON-RPC version".into());
            }
            if msg.get("id").is_none() && msg.get("method").is_some() {
                continue;
            }
            if msg["id"] != id {
                return Err("unexpected JSON-RPC response id".into());
            }
            // A JSON-RPC error (including invalid params) is a transport failure, never a
            // refusal. Tool results are checked against the declaration in call().
            if msg.get("error").is_some() {
                return Err(format!("MCP {method} returned a JSON-RPC error").into());
            }
            return msg
                .get("result")
                .cloned()
                .ok_or_else(|| "missing MCP result".into());
        }
    }
    fn call(
        &mut self,
        name: &str,
        args: Value,
        marker: Option<&serde_json::Map<String, Value>>,
    ) -> Result<Observation> {
        let reply = self.request("tools/call", json!({"name":name,"arguments":args}))?;
        self.process.drain_ready(self.deadline)?;
        let content = reply["content"]
            .as_array()
            .ok_or("MCP response missing content")?;
        let is_error = reply
            .get("isError")
            .map(|v| v.as_bool().ok_or("invalid isError"))
            .transpose()?
            .unwrap_or(false);
        let refused = is_error
            && marker.is_some_and(|marker| {
                !marker.is_empty()
                    && reply["structuredContent"]
                        .as_object()
                        .is_some_and(|object| {
                            marker
                                .iter()
                                .all(|(key, value)| object.get(key) == Some(value))
                        })
            });
        let result = match reply.get("structuredContent") {
            Some(obj)
                if obj
                    .as_object()
                    .is_some_and(|o| o.len() == 1 && o.contains_key("result")) =>
            {
                obj["result"].clone()
            }
            Some(obj) => obj.clone(),
            None if content.len() == 1 && content[0]["type"] == "text" => {
                content[0]["text"].clone()
            }
            None => json!(content),
        };
        Ok(Observation {
            result,
            ok: !is_error,
            refused,
            exit: None,
            stdout: String::new(),
            stderr: String::new(),
        })
    }
}
