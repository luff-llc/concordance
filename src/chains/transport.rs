use super::*;
use crate::controls::{Argument, Control};
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
};

#[derive(Serialize)]
pub(super) struct Observation {
    pub result: Value,
    pub exit: Option<i32>,
    pub ok: bool,
    pub refused: bool,
    pub stdout: String,
    pub stderr: String,
}
pub(super) fn command(exe: &str, args: &[String], cwd: &Path, clock: Option<&str>) -> Command {
    let mut cmd = Command::new(exe);
    cmd.args(args).current_dir(cwd);
    for (k, _) in std::env::vars_os() {
        let key = k.to_string_lossy();
        if key.starts_with("GIT_") || key.starts_with("CONCORDANCE_") {
            cmd.env_remove(k);
        }
    }
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CEILING_DIRECTORIES", cwd.parent().unwrap_or(cwd));
    if let Some(today) = clock {
        cmd.env("CONCORDANCE_TODAY", today);
    }
    cmd
}
/// `refusal` is the control's declared refusal exit codes; `None` for plain commands.
/// Only a declared code counts as a refusal, so a crash or signal is never one.
pub(super) fn cli(
    mut cmd: Command,
    input: Option<&Value>,
    refusal: Option<&[i32]>,
) -> Result<Observation> {
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    if let Some(input) = input {
        serde_json::to_writer(child.stdin.take().ok_or("missing stdin")?, input)?
    }
    let output = child.wait_with_output()?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let ok = output.status.success();
    let result = serde_json::from_str(&stdout)
        .unwrap_or_else(|_| Value::String(stdout.trim_end_matches('\n').into()));
    Ok(Observation {
        ok,
        refused: !ok
            && output
                .status
                .code()
                .is_some_and(|code| refusal.is_some_and(|codes| codes.contains(&code))),
        exit: output.status.code(),
        result,
        stdout,
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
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
            Argument::Literal(s) => Ok(s.clone()),
            Argument::Shared { .. } => control.tool.clone().ok_or_else(|| "missing tool".into()),
            Argument::Field { input } => fields
                .get(input)
                .map(plain)
                .ok_or_else(|| format!("missing input {input}").into()),
        })
        .collect()
}
pub(super) struct Mcp {
    child: Child,
    output: std::sync::mpsc::Receiver<std::io::Result<String>>,
    next: u64,
}
impl Drop for Mcp {
    fn drop(&mut self) {
        self.child.stdin.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Mcp {
    pub fn open(mut cmd: Command) -> Result<Self> {
        let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let reader = BufReader::new(child.stdout.take().ok_or("missing MCP output")?);
        let (sender, output) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            for line in reader.lines() {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let mut m = Self {
            child,
            output,
            next: 1,
        };
        let result=m.request("initialize",json!({"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"concordance","version":env!("CARGO_PKG_VERSION")}}))?;
        if result
            .get("protocolVersion")
            .and_then(Value::as_str)
            .is_none()
        {
            return Err("invalid MCP initialization".into());
        }
        m.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
        Ok(m)
    }
    fn send(&mut self, msg: Value) -> Result<()> {
        let stdin = self.child.stdin.as_mut().ok_or("closed MCP input")?;
        serde_json::to_writer(&mut *stdin, &msg)?;
        stdin.write_all(b"\n")?;
        stdin.flush()?;
        Ok(())
    }
    fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next;
        self.next += 1;
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let line = self
                .output
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .map_err(|e| format!("MCP {method}: {e}"))??;
            let msg: Value = serde_json::from_str(&line)?;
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
            // refusal: only a tool result with isError is the application saying no.
            if let Some(err) = msg.get("error") {
                return Err(format!("MCP {method}: {err}").into());
            }
            return msg
                .get("result")
                .cloned()
                .ok_or_else(|| "missing MCP result".into());
        }
    }
    pub fn call(&mut self, name: &str, args: Value) -> Result<Observation> {
        let reply = self.request("tools/call", json!({"name":name,"arguments":args}))?;
        let content = reply["content"]
            .as_array()
            .ok_or("MCP response missing content")?;
        let refused = reply
            .get("isError")
            .map(|v| v.as_bool().ok_or("invalid isError"))
            .transpose()?
            .unwrap_or(false);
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
            ok: !refused,
            refused,
            exit: None,
            stdout: String::new(),
            stderr: String::new(),
        })
    }
}
