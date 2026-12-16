// SPDX-License-Identifier: AGPL-3.0-or-later
//! MCP over stdio: newline-delimited JSON-RPC 2.0, one message per line.
//!
//! A small synchronous loop on purpose. Every tool call is a blocking DuckDB
//! query on one connection, so there is nothing for an async runtime to do, and
//! an SDK would bring a runtime and a few hundred crates for five methods:
//! `initialize`, `notifications/initialized`, `ping`, `tools/list`,
//! `tools/call`. stdout carries protocol messages only; logs go to stderr.

//!
//! # `source` and `semantic` on the wire
//!
//! Every tool answer is built with the full `source` block (which layers,
//! their trust, signers, snapshots) and, where names were matched, the full
//! `semantic` block. Sent whole with every reply they were a fifth to a third
//! of the bytes a caller read. The wire ([`compact`]) sends `source` IN FULL:
//!
//! - once per session: in the `initialize` result (`_meta`), or failing that
//!   in the first answer;
//! - in every `overview`;
//! - in the first answer after it CHANGES (a `remember` restacks the layers);
//! - in EVERY answer while any layer is in a state other than `verified`
//!   (unsigned, a device-signed slice, no manifest, an unreadable manifest, a
//!   failed check). A trust state that is not clean is never abbreviated.
//!
//! Only otherwise, that is while every layer is verified and nothing has
//! changed since the block last went out, is it sent in brief:
//! `"source": {"id": …, "trust": "verified"}`, where `id` names the full
//! block last sent. Keys that qualify the one answer (`text_*`: which layers
//! or fields a text search did not cover) are always kept.
//!
//! `semantic` says nothing about trust and is cut whenever it is unchanged:
//! `"on"` / `"absent"`; in full whenever a layer's vectors were ignored.
//!
//! `--full-source` (`RM_MCP_FULL_SOURCE=1`) turns the brief forms off.

use std::cell::{Cell, RefCell};
use std::io::{BufRead, Write};

use serde_json::{json, Map, Value};

use crate::session::Session;
use crate::tools;

/// The protocol revisions this server answers to, newest first.
pub const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// What this session has sent in full, so that it is not sent again until it
/// changes. Lives in the [`Session`] (one per served connection).
#[derive(Default)]
pub struct Wire {
    /// Send the full blocks with every reply (`--full-source`).
    pub full: Cell<bool>,
    source_sent: RefCell<Option<String>>,
    semantic_sent: RefCell<Option<String>>,
}

/// A short, stable name for a block's content: the same block has the same id
/// in every process, so a caller can tell "unchanged" across restarts.
fn block_id(block: &Value) -> String {
    let id = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, block.to_string().as_bytes());
    id.simple().to_string()[..8].to_string()
}

/// The one trust state a brief `source` may stand for.
const CLEAN: &str = "verified";

/// The full `source` block of `session`, with its id.
pub fn full_source(session: &Session) -> Value {
    let mut block = session.source(false);
    block["id"] = json!(block_id(&block));
    block
}

/// Cut the `source` and `semantic` blocks of a tool answer to their brief
/// forms where the module docs allow it, and note what went out in full.
pub fn compact(session: &Session, tool: &str, answer: &mut Value) {
    let wire = &session.wire;
    let Some(o) = answer.as_object_mut() else {
        return;
    };
    if let Some(given) = o.get_mut("source") {
        // The session's block, without what qualifies this one answer.
        let base = session.source(false);
        let id = block_id(&base);
        let states: Vec<String> = base["layers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|l| l["trust"].as_str().unwrap_or("unknown").to_string())
            .collect();
        // Not clean: any layer that is not verified. Then the block is never cut.
        let clean = !states.is_empty() && states.iter().all(|s| s == CLEAN);
        let unchanged = wire.source_sent.borrow().as_deref() == Some(id.as_str());
        if wire.full.get() || tool == "overview" || !clean || !unchanged {
            given["id"] = json!(id);
            *wire.source_sent.borrow_mut() = Some(id);
        } else {
            let mut brief = Map::new();
            brief.insert("id".into(), json!(id));
            brief.insert("trust".into(), json!(CLEAN));
            for (k, v) in given.as_object().into_iter().flatten() {
                if k.starts_with("text_") {
                    brief.insert(k.clone(), v.clone());
                }
            }
            *given = Value::Object(brief);
        }
    }
    if let Some(given) = o.get_mut("semantic") {
        let id = block_id(given);
        let unchanged = wire.semantic_sent.borrow().as_deref() == Some(id.as_str());
        // A layer whose vectors were ignored is a caveat on every answer.
        let caveat = given.get("ignored_layers").is_some();
        if wire.full.get() || tool == "overview" || caveat || !unchanged {
            *wire.semantic_sent.borrow_mut() = Some(id);
        } else {
            *given = match given.as_str() {
                Some(text) => json!(text.split([':', '.']).next().unwrap_or(text).trim()),
                None => json!("on"),
            };
        }
    }
}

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
        Err(message) => {
            json!({"content": [{"type": "text", "text": json!({"error": message}).to_string()}], "isError": true})
        }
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
        return Some(error(
            Value::Null,
            -32600,
            "invalid request: expected a JSON object (batches are not supported)",
        ));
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
            let asked = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or("");
            let version = if PROTOCOL_VERSIONS.contains(&asked) {
                asked
            } else {
                PROTOCOL_VERSIONS[0]
            };
            // The blocks every later answer refers to, in full, once.
            let source = full_source(session);
            let semantic = session.semantic.status_json();
            *session.wire.source_sent.borrow_mut() = source["id"].as_str().map(String::from);
            *session.wire.semantic_sent.borrow_mut() = Some(block_id(&semantic));
            result(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "ros-madair-mcp", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": tools::instructions_for(session),
                    "_meta": {"source": source, "semantic": semantic},
                }),
            )
        }
        "ping" => result(id, json!({})),
        "tools/list" => result(id, tools::tool_list_for(session)),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(error(
                    id,
                    -32602,
                    "invalid params: tools/call needs a string \"name\"",
                ));
            };
            let args = params.get("arguments").cloned().unwrap_or(Value::Null);
            // `get` also takes the bare record id.
            if !(args.is_null()
                || args.is_object()
                || (matches!(name, "get" | "find" | "scene") && args.is_string()))
            {
                return Some(error(
                    id,
                    -32602,
                    "invalid params: \"arguments\" must be an object",
                ));
            }
            if !["overview", "query", "browse", "get", "find", "scene"].contains(&name) {
                return Some(error(id, -32602, format!("unknown tool '{name}'")));
            }
            let started = std::time::Instant::now();
            let mut outcome = tools::call(session, name, args);
            if let Ok(answer) = &mut outcome {
                compact(session, name, answer);
            }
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
/// `remember` (or of `graft`, where there is a branch library, or of `extend`,
/// where there is the ontology) on a server
/// with a memory directory runs here; everything else
/// (and `remember` on a read-only server, which is then an unknown tool) goes
/// through [`handle_line`] unchanged.
pub fn handle_line_mut(session: &mut Session, line: &str) -> Option<Value> {
    if session.memory.is_some() {
        if let Ok(msg) = serde_json::from_str::<Value>(line.trim()) {
            let params = &msg["params"];
            let tool = match params["name"].as_str() {
                Some("remember") => "remember",
                // Present only with a branch library; without one it is an unknown tool.
                Some("graft") if session.branches.is_some() => "graft",
                // Present only with the ontology.
                Some("extend") if session.ontology.is_some() => "extend",
                _ => "",
            };
            if msg["method"] == "tools/call" && !tool.is_empty() && !msg["id"].is_null() {
                let args = params.get("arguments").cloned().unwrap_or(Value::Null);
                if !(args.is_null() || args.is_object()) {
                    return Some(error(
                        msg["id"].clone(),
                        -32602,
                        "invalid params: \"arguments\" must be an object",
                    ));
                }
                let started = std::time::Instant::now();
                let mut outcome = tools::call_mut(session, tool, args);
                if let Ok(answer) = &mut outcome {
                    compact(session, tool, answer);
                }
                eprintln!(
                    "ros-madair-mcp: {tool} {} in {} ms",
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
pub fn serve(
    session: &mut Session,
    input: impl BufRead,
    mut output: impl Write,
) -> std::io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if let Some(reply) = handle_line_mut(session, &line) {
            writeln!(output, "{reply}")?;
            output.flush()?;
        }
    }
    Ok(())
}
