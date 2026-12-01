// SPDX-License-Identifier: AGPL-3.0-or-later
//! MCP over stdio: newline-delimited JSON-RPC 2.0, one message per line.
//!
//! A small synchronous loop on purpose. Every tool call is a blocking DuckDB
//! query on one connection, so there is nothing for an async runtime to do, and
//! an SDK would bring a runtime and a few hundred crates for five methods:
//! `initialize`, `notifications/initialized`, `ping`, `tools/list`,
//! `tools/call`. stdout carries protocol messages only; logs go to stderr.

use std::io::{BufRead, Write};

use serde_json::{json, Value};

use crate::session::Session;
use crate::tools;

/// The protocol revisions this server answers to, newest first.
pub const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

fn error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message.into()}})
}

fn result(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// A tool's answer as an MCP `tools/call` result: one compact JSON text block.
fn tool_result(outcome: Result<Value, String>) -> Value {
    match outcome {
        Ok(v) => json!({"content": [{"type": "text", "text": v.to_string()}], "isError": false}),
        Err(message) => json!({"content": [{"type": "text", "text": json!({"error": message}).to_string()}], "isError": true}),
    }
}

/// Handle one line. `None` = nothing to send (a notification, or a blank line).
pub fn handle_line(session: &Session, line: &str) -> Option<Value> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let msg: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return Some(error(Value::Null, -32700, format!("parse error: {e}"))),
    };
    let Some(obj) = msg.as_object() else {
        return Some(error(Value::Null, -32600, "invalid request: expected a JSON object (batches are not supported)"));
    };
    let id = obj.get("id").cloned();
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        // A response to something we never asked, or junk: answer only if it has an id.
        return match id {
            Some(id) if obj.contains_key("result") || obj.contains_key("error") => {
                let _ = id;
                None
            }
            Some(id) => Some(error(id, -32600, "invalid request: no method")),
            None => Some(error(Value::Null, -32600, "invalid request: no method")),
        };
    };
    let params = obj.get("params").cloned().unwrap_or(Value::Null);
    let Some(id) = id else {
        // A notification (`notifications/initialized`, `notifications/cancelled`, …).
        return None;
    };
    Some(match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
            let version = if PROTOCOL_VERSIONS.contains(&asked) { asked } else { PROTOCOL_VERSIONS[0] };
            result(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "ros-madair-mcp", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": tools::instructions_for(session),
                }),
            )
        }
        "ping" => result(id, json!({})),
        "tools/list" => result(id, tools::tool_list_for(session)),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(error(id, -32602, "invalid params: tools/call needs a string \"name\""));
            };
            let args = params.get("arguments").cloned().unwrap_or(Value::Null);
            // `get` also takes the bare record id.
            if !(args.is_null() || args.is_object() || (matches!(name, "get" | "find" | "scene") && args.is_string())) {
                return Some(error(id, -32602, "invalid params: \"arguments\" must be an object"));
            }
            if !["overview", "query", "browse", "get", "find", "scene"].contains(&name) {
                return Some(error(id, -32602, format!("unknown tool '{name}'")));
            }
            let started = std::time::Instant::now();
            let outcome = tools::call(session, name, args);
            eprintln!(
                "ros-madair-mcp: {name} {} in {} ms",
                if outcome.is_ok() { "ok" } else { "refused" },
                started.elapsed().as_millis()
            );
            result(id, tool_result(outcome))
        }
        other => error(id, -32601, format!("method not found: {other}")),
    })
}

/// [`handle_line`] for a session that may be written to: a `tools/call` of
/// `remember` on a server with a memory directory runs here; everything else
/// (and `remember` on a read-only server, which is then an unknown tool) goes
/// through [`handle_line`] unchanged.
pub fn handle_line_mut(session: &mut Session, line: &str) -> Option<Value> {
    if session.memory.is_some() {
        if let Ok(msg) = serde_json::from_str::<Value>(line.trim()) {
            let params = &msg["params"];
            if msg["method"] == "tools/call" && params["name"] == "remember" && !msg["id"].is_null() {
                let args = params.get("arguments").cloned().unwrap_or(Value::Null);
                if !(args.is_null() || args.is_object()) {
                    return Some(error(msg["id"].clone(), -32602, "invalid params: \"arguments\" must be an object"));
                }
                let started = std::time::Instant::now();
                let outcome = tools::call_mut(session, "remember", args);
                eprintln!(
                    "ros-madair-mcp: remember {} in {} ms",
                    if outcome.is_ok() { "ok" } else { "refused" },
                    started.elapsed().as_millis()
                );
                return Some(result(msg["id"].clone(), tool_result(outcome)));
            }
        }
    }
    handle_line(session, line)
}

/// Serve until the input ends.
pub fn serve(session: &mut Session, input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if let Some(reply) = handle_line_mut(session, &line) {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}
