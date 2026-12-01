//! Stdio transport. Network destinations, evidence branch and identities come only from Binding.
use super::{Binding, Draft};
use crate::Result;
use serde::Deserialize;
use serde_json::{json, Value};
use std::io::{self, BufRead, Read, Write};

const LATEST: &str = "2025-11-25";
const MAX_FRAME: usize = 4 * 1024 * 1024;

fn tools() -> Value {
    let text = json!({"type":"string","minLength":1});
    let observations = json!({"type":"object","additionalProperties":false,
        "properties":{"environment":{"type":"object"},"units":{"type":"array","items":{"type":"object"}},"notes":{"type":"string"}},
        "required":["environment","units"]});
    let fields = json!({"message":text,"checkId":text,"date":text,"observations":observations,"supersedes":text});
    let mut publish = fields.clone();
    publish["expectedDigest"] = json!({"type":"string","pattern":"^[0-9a-f]{64}$"});
    let tool = |name: &str, description: &str, properties: Value, required: Value, read_only: bool| {
        json!({"name":name, "description":description,
            "inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false},
            "annotations":{"readOnlyHint":read_only,"destructiveHint":false,"idempotentHint":true,"openWorldHint":true}})
    };
    json!({"tools":[
        tool("participant_inbox", "Read one page of requests addressed to this participant at the configured PR revision.",
            json!({"after":{"type":"integer","minimum":0}}), json!([]), true),
        tool("participant_request", "Read an addressed request, its published claim and missing units.",
            json!({"message":text}), json!(["message"]), true),
        tool("participant_draft", "Preview a check and its digest from the observations supplied by this participant.",
            fields, json!(["message","checkId","date","observations"]), true),
        tool("participant_return", "Publish the previewed check and return its digest to the addressed Galley request.",
            publish, json!(["message","checkId","date","observations","expectedDigest"]), false)
    ]})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InboxArgs { #[serde(default)] after: u64 }

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShowArgs { message: String }

fn call(binding: &Binding, name: &str, args: Value) -> Result<Value> {
    match name {
        "participant_inbox" => binding.inbox(serde_json::from_value::<InboxArgs>(args)?.after),
        "participant_request" => binding.show(&serde_json::from_value::<ShowArgs>(args)?.message),
        "participant_draft" | "participant_return" => {
            let draft: Draft = serde_json::from_value(args)?;
            binding.prepare(draft, name == "participant_return")
        }
        _ => Err("unknown participant tool".into()),
    }
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn response(binding: &Binding, initialized: &mut bool, frame: &Value) -> Option<Value> {
    let id = &frame["id"];
    let Some(method) = frame["method"].as_str() else {
        return Some(error(id, -32600, "Expected a JSON-RPC method"));
    };
    if frame["jsonrpc"] != "2.0" { return Some(error(id, -32600, "Expected JSON-RPC 2.0")); }
    // Notifications never execute a tool.
    frame.get("id")?;
    if !(id.is_string() || id.is_number()) { return Some(error(&Value::Null, -32600, "Invalid request ID")); }
    let result = match method {
        "initialize" if !*initialized => {
            let Some(requested) = frame["params"]["protocolVersion"].as_str() else {
                return Some(error(id, -32602, "Missing protocol version"));
            };
            let version = match requested {
                "2025-11-25" | "2025-06-18" | "2025-03-26" | "2024-11-05" => requested,
                _ => LATEST,
            };
            *initialized = true;
            json!({"protocolVersion":version,"serverInfo":{"name":"concordance-project-participant",
                "version":env!("CARGO_PKG_VERSION")},"capabilities":{"tools":{}},
                "instructions":"Read an addressed request, supply observations to draft, then pass the previewed digest to return."})
        }
        "ping" => json!({}),
        _ if !*initialized => return Some(error(id, -32600, "Initialize the participant session first")),
        "tools/list" => tools(),
        "tools/call" => {
            let Some(name) = frame["params"]["name"].as_str() else {
                return Some(error(id, -32602, "Missing tool name"));
            };
            let args = frame["params"].get("arguments").cloned().unwrap_or_else(|| json!({}));
            match call(binding, name, args) {
                Ok(data) => json!({"content":[{"type":"text","text":data.to_string()}],"structuredContent":data}),
                Err(e) => json!({"isError":true,"content":[{"type":"text","text":e.to_string()}]}),
            }
        }
        _ => return Some(error(id, -32601, "Unknown method")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

pub(super) fn serve(binding: &Binding) -> Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut initialized = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        let count = (&mut input).take((MAX_FRAME + 1) as u64).read_until(b'\n', &mut line)?;
        if count == 0 { return Ok(()); }
        if count > MAX_FRAME { return Err("participant MCP input exceeds 4 MiB".into()); }
        let reply = match serde_json::from_slice(&line) {
            Ok(frame) => response(binding, &mut initialized, &frame),
            Err(_) => Some(error(&Value::Null, -32700, "Invalid JSON")),
        };
        if let Some(reply) = reply {
            serde_json::to_writer(&mut output, &reply)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
}
