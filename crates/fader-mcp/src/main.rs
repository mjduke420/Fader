//! `fader-mcp`: a Model Context Protocol server over stdio. An AI assistant
//! (Claude Code, Hermes, ...) starts it, and it passes the assistant's tool
//! calls to the Fader that is open on this machine.

mod tools;

use fader_control::{client, Op};
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};

const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];
const INSTRUCTIONS: &str = "Fader is a pattern-based DAW: a channel rack of instruments, patterns of steps and notes, a playlist and a mixer. Call get_project first. \
Build beats with add_channel (kit sounds from list_sounds, `synth`, or the `bass` synth), \
set_steps for drums and set_notes for melodies and basslines, then shape the sound with \
update_channel and update_mixer_track (amp, eq, crush, filter, delay, reverb) and press play. \
Every change appears in the open app and can be undone there with Ctrl+Z.";

fn main() {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            break;
        };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(message) => handle(&message, &client::send),
            Err(e) => Some(error_reply(
                Value::Null,
                -32700,
                &format!("parse error: {e}"),
            )),
        };
        if let Some(reply) = reply {
            let written = serde_json::to_writer(&mut stdout, &reply)
                .map_err(std::io::Error::from)
                .and_then(|()| stdout.write_all(b"\n"))
                .and_then(|()| stdout.flush());
            if written.is_err() {
                break;
            }
        }
    }
}

fn error_reply(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// Answers one JSON-RPC message; notifications get no answer. `call` sends
/// an op to the app.
fn handle(message: &Value, call: &dyn Fn(&Op) -> Result<Value, String>) -> Option<Value> {
    let id = message.get("id").cloned()?;
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => initialize(&params),
        "ping" => json!({}),
        "tools/list" => json!({ "tools": tools::list() }),
        "tools/call" => call_tool(&params, call),
        _ => return Some(error_reply(id, -32601, &format!("unknown method {method}"))),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn initialize(params: &Value) -> Value {
    let asked = params.get("protocolVersion").and_then(Value::as_str);
    let version = asked
        .filter(|v| PROTOCOL_VERSIONS.contains(v))
        .unwrap_or(PROTOCOL_VERSIONS[0]);
    json!({
        "protocolVersion": version,
        "capabilities": {"tools": {}},
        "serverInfo": {"name": "fader", "version": env!("CARGO_PKG_VERSION")},
        "instructions": INSTRUCTIONS,
    })
}

/// Runs a tool: its name and arguments become an `Op`. Failures are tool
/// results marked as errors, so the assistant sees why and can try again.
fn call_tool(params: &Value, call: &dyn Fn(&Op) -> Result<Value, String>) -> Value {
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    let mut fields = match params.get("arguments") {
        Some(Value::Object(args)) => args.clone(),
        _ => Map::new(),
    };
    fields.insert("op".into(), Value::String(name.to_string()));
    let outcome = serde_json::from_value::<Op>(Value::Object(fields))
        .map_err(|e| format!("bad arguments for {name}: {e}"))
        .and_then(|op| call(&op));
    let (text, is_error) = match outcome {
        Ok(value) => (
            serde_json::to_string_pretty(&value).unwrap_or_default(),
            false,
        ),
        Err(message) => (message, true),
    };
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_app(_: &Op) -> Result<Value, String> {
        Err("Fader is not running".into())
    }

    fn request(method: &str, params: Value) -> Value {
        json!({"jsonrpc": "2.0", "id": 7, "method": method, "params": params})
    }

    #[test]
    fn initialize_agrees_a_version_and_offers_tools() {
        let reply = handle(
            &request("initialize", json!({"protocolVersion": "2024-11-05"})),
            &no_app,
        )
        .expect("a reply");
        assert_eq!(reply["id"], 7);
        assert_eq!(reply["result"]["protocolVersion"], "2024-11-05");
        assert!(reply["result"]["capabilities"]["tools"].is_object());
        let newer = handle(
            &request("initialize", json!({"protocolVersion": "2099-01-01"})),
            &no_app,
        )
        .expect("a reply");
        assert_eq!(newer["result"]["protocolVersion"], PROTOCOL_VERSIONS[0]);
    }

    #[test]
    fn notifications_get_no_reply() {
        let note = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
        assert_eq!(handle(&note, &no_app), None);
    }

    #[test]
    fn every_listed_tool_names_a_real_op() {
        let reply = handle(&request("tools/list", json!({})), &no_app).expect("a reply");
        let tools = reply["result"]["tools"].as_array().expect("tools");
        assert_eq!(tools.len(), 16);
        // Each tool with its required fields filled in must parse as an Op.
        let sample_args = json!({
            "bpm": 120, "name": "x", "instrument": {"kind": "bass"}, "channel": 0,
            "pattern": 0, "steps": [0], "notes": [], "changes": {}, "track": 0,
            "bars": 1, "clips": [], "swing": 0.5,
            "root": 9, "scale": "Minor",
        });
        for tool in tools {
            let name = tool["name"].as_str().expect("name");
            let mut fields = Map::new();
            for field in tool["inputSchema"]["required"]
                .as_array()
                .expect("required")
            {
                let field = field.as_str().expect("field");
                fields.insert(field.into(), sample_args[field].clone());
            }
            fields.insert("op".into(), json!(name));
            assert!(
                serde_json::from_value::<Op>(Value::Object(fields)).is_ok(),
                "{name} does not map to an op"
            );
        }
    }

    #[test]
    fn a_tool_call_becomes_an_op_and_returns_its_result() {
        let app = |op: &Op| match op {
            Op::SetSteps { steps, .. } => Ok(json!({ "steps": steps.len() })),
            _ => Err("unexpected".into()),
        };
        let call = request(
            "tools/call",
            json!({"name": "set_steps", "arguments": {"pattern": 0, "channel": 1, "steps": [0, 8]}}),
        );
        let reply = handle(&call, &app).expect("a reply");
        assert_eq!(reply["result"]["isError"], false);
        assert!(reply["result"]["content"][0]["text"]
            .as_str()
            .expect("text")
            .contains("\"steps\": 2"));
    }

    #[test]
    fn failures_come_back_as_tool_errors_the_ai_can_read() {
        let call = request("tools/call", json!({"name": "stop", "arguments": {}}));
        let reply = handle(&call, &no_app).expect("a reply");
        assert_eq!(reply["result"]["isError"], true);
        assert_eq!(
            reply["result"]["content"][0]["text"],
            "Fader is not running"
        );
        let bad = request("tools/call", json!({"name": "set_tempo", "arguments": {}}));
        let reply = handle(&bad, &no_app).expect("a reply");
        assert_eq!(reply["result"]["isError"], true);
        let unknown = handle(&request("resources/list", json!({})), &no_app).expect("a reply");
        assert_eq!(unknown["error"]["code"], -32601);
    }
}
