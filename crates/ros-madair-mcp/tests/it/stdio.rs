// SPDX-License-Identifier: AGPL-3.0-or-later
//! The server as a process: spawn the binary against the fixture head and
//! drive it over stdio, one JSON-RPC message per line.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{json, Value};

use crate::fixture;
use fixture::*;

struct Server {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next: u64,
}

impl Server {
    fn start(head: &(std::path::PathBuf, std::path::PathBuf), extra: &[&str]) -> Server {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ros-madair-mcp"))
            .arg("--layer")
            .arg(&head.0)
            .arg("--graphs")
            .arg(&head.1)
            .args(extra)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn ros-madair-mcp");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Server {
            child,
            stdin,
            stdout,
            next: 1,
        }
    }

    fn send_raw(&mut self, line: &str) {
        writeln!(self.stdin, "{line}").unwrap();
        self.stdin.flush().unwrap();
    }

    /// The next line of stdout, which must be one JSON-RPC message.
    fn read(&mut self) -> Value {
        let mut line = String::new();
        let n = self.stdout.read_line(&mut line).unwrap();
        assert!(n > 0, "the server closed stdout");
        let v: Value = serde_json::from_str(&line)
            .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {line}"));
        assert_eq!(v["jsonrpc"], "2.0", "{line}");
        v
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send_raw(
            &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string(),
        );
        let v = self.read();
        assert_eq!(v["id"], id, "{v}");
        v
    }

    /// `tools/call`: `(the tool's JSON answer, isError)`.
    fn call(&mut self, tool: &str, args: Value) -> (Value, bool) {
        let v = self.request("tools/call", json!({"name": tool, "arguments": args}));
        let result = &v["result"];
        assert!(result.is_object(), "no result: {v}");
        let content = result["content"].as_array().unwrap();
        assert_eq!(content.len(), 1);
        assert_eq!(content[0]["type"], "text");
        let text = content[0]["text"].as_str().unwrap();
        assert!(
            !text.contains('\n') && !text.contains(": null") && !text.contains(":null"),
            "compact, no nulls: {text}"
        );
        (
            serde_json::from_str(text).unwrap(),
            result["isError"].as_bool().unwrap(),
        )
    }

    fn ok(&mut self, tool: &str, args: Value) -> Value {
        let (v, is_error) = self.call(tool, args.clone());
        assert!(!is_error, "{tool} {args}: {v}");
        // Every answer says where it came from: the block in full, or its id
        // and the trust state of each layer.
        let source = &v["source"];
        assert!(
            source["id"].is_string() && (source["layers"].is_array() || !source["trust"].is_null()),
            "{v}"
        );
        v
    }

    fn initialize(&mut self) -> Value {
        let v = self.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}}),
        );
        // A notification gets no reply; the next read must be the next answer.
        self.send_raw(
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string(),
        );
        v
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn a_whole_session_over_stdio() {
    let mut s = Server::start(base(), &[]);

    // initialize: version echoed, tools capability, the generic system prompt.
    let init = s.initialize();
    let r = &init["result"];
    assert_eq!(r["protocolVersion"], "2025-06-18");
    assert!(r["capabilities"]["tools"].is_object());
    assert_eq!(r["serverInfo"]["name"], "ros-madair-mcp");
    let instructions = r["instructions"].as_str().unwrap();
    assert!(instructions.contains("Call `overview` once"));
    assert!(instructions.contains("two or three alternative names"));
    assert!(instructions.contains("Never invent ids"));

    assert_eq!(s.request("ping", json!({}))["result"], json!({}));

    // tools/list: exactly the four, each with a schema and a description.
    let list = s.request("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        ["overview", "query", "browse", "get", "find", "scene"]
    );
    for t in tools {
        assert_eq!(t["inputSchema"]["type"], "object", "{t}");
        assert!(t["description"].as_str().unwrap().len() > 80, "{t}");
    }

    // overview
    let v = s.ok("overview", json!({}));
    assert_eq!(v["models"].as_array().unwrap().len(), 3);
    assert_eq!(v["text_search"], true);
    assert_eq!(v["source"]["layers"][0]["trust"], "unsigned");

    // query, exact references
    let v = s.ok("query", json!({"model": G_SITE, "where": {"concept": {"path": "material", "op": "is", "value": SILVER}}}));
    assert_eq!(v["count"], 1);
    assert_eq!(
        v["results"],
        json!([{"id": site(3), "name": "Silver Mill"}])
    );
    assert!(v["resolved_as"].get("slots").is_none());

    // query, guesses that resolve and run
    let v = s.ok(
        "query",
        json!({"model": {"guess": "sites"},
               "where": {"concept": {"path": {"guess": "building material", "property": "P45"},
                                     "value": {"guess": ["aurum", "gold"], "under": "metals"}}}}),
    );
    assert_eq!(v["count"], 1);
    assert_eq!(v["results"][0]["name"], "Gold Hall");
    assert_eq!(
        v["resolved_as"]["where"],
        json!({"concept": {"path": "material", "op": "descendant_or_self_of", "value": GOLD_METAL}})
    );
    assert_eq!(v["resolved_as"]["model"], G_SITE);
    assert_eq!(v["resolved_as"]["slots"].as_array().unwrap().len(), 3);
    assert_eq!(v["resolved_as"]["names"][GOLD_METAL], "gold");

    // query, an ambiguous slot: the same label in two branches of one vocabulary
    let v = s.ok("query", json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": "gold"}}}}));
    assert_eq!(v["status"], "needs_choice");
    assert!(v.get("count").is_none());
    let slot = &v["needs_choice"][0];
    assert_eq!(slot["slot"], "where.concept.value");
    assert_eq!(slot["status"], "ambiguous");
    let paths: Vec<&str> = slot["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        paths,
        ["Materials > metal > gold", "Materials > plastic > gold"]
    );
    for c in slot["candidates"].as_array().unwrap() {
        for key in ["id", "label", "path", "matched", "records", "in_scope"] {
            assert!(c.get(key).is_some(), "candidate lacks {key}: {c}");
        }
    }

    // query, unmatched
    let v = s.ok("query", json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": "zirconium"}}}}));
    assert_eq!(v["needs_choice"][0]["status"], "unmatched");
    assert!(!v["needs_choice"][0]["candidates"]
        .as_array()
        .unwrap()
        .is_empty());
    assert!(v["needs_choice"][0]["note"]
        .as_str()
        .unwrap()
        .contains("`browse`"));

    // query, an empty result with per-condition counts
    let v = s.ok(
        "query",
        json!({"model": "site", "where": {"all": [
            {"concept": {"path": "material", "value": {"guess": "bronze"}}},
            {"range": {"path": "built", "from": "1800", "to": "1900"}}]}}),
    );
    assert_eq!(v["count"], 0);
    assert_eq!(v["empty"]["conditions"][0]["count"], 0);
    assert_eq!(v["empty"]["conditions"][0]["broader"]["label"], "metal");
    assert_eq!(v["empty"]["conditions"][0]["broader"]["records"], 3);
    assert_eq!(v["empty"]["conditions"][1]["count"], 1);

    // text was used: the source block is still there (every layer is indexed, so no gap is listed)
    let v = s.ok("query", json!({"model": "site", "text": "forge"}));
    assert_eq!(v["results"][0]["name"], "Old Forge");
    assert!(v["source"].get("text_unindexed").is_none());

    // browse
    let v = s.ok(
        "browse",
        json!({"model": "site", "field": {"guess": "material"}}),
    );
    assert_eq!(v["top"][0]["label"], "metal");
    assert_eq!(v["top"][0]["records"], 3);

    // get
    let v = s.ok("get", json!({"id": site(4), "fields": ["built"]}));
    assert_eq!(v["name"], "Old Forge");
    assert!(v["record"].to_string().contains("1700"));

    // A refusal is a tool error the model can read, not a protocol error.
    let (v, is_error) = s.call(
        "query",
        json!({"model": "site", "where": {"concept": {"path": "built", "value": "x"}}}),
    );
    assert!(is_error);
    assert!(v["error"]
        .as_str()
        .unwrap()
        .contains("'built' is a date field"));
    let (v, is_error) = s.call("query", json!({"modle": "site"}));
    assert!(is_error);
    assert!(v["error"].as_str().unwrap().contains("bad arguments"));

    // Malformed requests are JSON-RPC errors, and the server keeps going.
    s.send_raw("{this is not json");
    let e = s.read();
    assert_eq!(e["error"]["code"], -32700);
    assert!(e["id"].is_null());
    s.send_raw("[1, 2, 3]");
    assert_eq!(s.read()["error"]["code"], -32600);
    assert_eq!(
        s.request("resources/list", json!({}))["error"]["code"],
        -32601
    );
    assert_eq!(
        s.request("tools/call", json!({"arguments": {}}))["error"]["code"],
        -32602
    );
    assert_eq!(
        s.request(
            "tools/call",
            json!({"name": "delete_everything", "arguments": {}})
        )["error"]["code"],
        -32602
    );
    assert_eq!(
        s.request("tools/call", json!({"name": "query", "arguments": "site"}))["error"]["code"],
        -32602
    );
    // Still alive and answering.
    let v = s.ok("query", json!({"model": "parish", "count_only": true}));
    assert_eq!(v["count"], 2);
}

#[test]
fn an_older_protocol_version_is_echoed_and_an_unknown_one_gets_ours() {
    let mut s = Server::start(base(), &[]);
    let v = s.request(
        "initialize",
        json!({"protocolVersion": "2024-11-05", "capabilities": {}}),
    );
    assert_eq!(v["result"]["protocolVersion"], "2024-11-05");
    let v = s.request(
        "initialize",
        json!({"protocolVersion": "1999-01-01", "capabilities": {}}),
    );
    assert_eq!(v["result"]["protocolVersion"], "2025-06-18");
}

#[test]
fn strict_refuses_an_unsigned_head_before_serving() {
    let head = base();
    let out = Command::new(env!("CARGO_BIN_EXE_ros-madair-mcp"))
        .arg("--layer")
        .arg(&head.0)
        .arg("--graphs")
        .arg(&head.1)
        .arg("--strict")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(out.stdout.is_empty(), "stdout is protocol only");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("cannot open") && err.to_lowercase().contains("unsigned"),
        "{err}"
    );
    // And with no arguments: usage on stderr, nothing on stdout.
    let out = Command::new(env!("CARGO_BIN_EXE_ros-madair-mcp"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!out.status.success() && out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("usage:"));
}

#[test]
fn layers_and_graphs_come_from_the_environment_too() {
    let head = base();
    let mut child = Command::new(env!("CARGO_BIN_EXE_ros-madair-mcp"))
        .env("RM_MCP_LAYERS", &head.0)
        .env("RM_MCP_GRAPHS", &head.1)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "overview"}})
    )
    .unwrap();
    drop(stdin);
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let v: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v["result"]["isError"], false, "{v}");
    child.wait().unwrap();
}

/// The base head, copied and signed: every layer of it is `verified`.
fn signed_base() -> (std::path::PathBuf, std::path::PathBuf) {
    let (head, graphs) = base().clone();
    let dir = scratch("stdio-signed");
    for entry in std::fs::read_dir(&head).unwrap() {
        let p = entry.unwrap().path();
        if p.is_file() {
            std::fs::copy(&p, dir.join(p.file_name().unwrap())).unwrap();
        }
    }
    ros_madair_emit::sign_head(&dir, &scratch("stdio-key").join("publisher.key")).unwrap();
    (dir, graphs)
}

/// Blind re-run: `source` and `semantic` were a fifth to a third of every byte
/// returned. While EVERY layer is verified, `source` goes out in full once
/// (`initialize`, `overview`, and again when it changes) and otherwise as its
/// id. While any layer is not verified it is never abbreviated.
#[test]
fn source_is_brief_only_while_every_layer_is_verified() {
    // A signed head: in full in `initialize`, then brief.
    let signed = signed_base();
    let mut s = Server::start(&signed, &[]);
    let init = s.initialize();
    let full = &init["result"]["_meta"]["source"];
    assert_eq!(full["layers"][0]["trust"], "verified", "{init}");
    assert!(
        full["layers"][0]["snapshot"].is_string()
            && full["layers"][0]["signers"].is_array()
            && full["id"].is_string(),
        "{init}"
    );
    assert!(
        init["result"]["_meta"]["semantic"]
            .as_str()
            .unwrap()
            .starts_with("absent"),
        "{init}"
    );
    assert!(init["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("`overview` gives it in full"));
    let v = s.ok("query", json!({"model": "site", "count_only": true}));
    assert_eq!(
        v["source"],
        json!({"id": full["id"], "trust": "verified"}),
        "{v}"
    );
    let v = s.ok("query", json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": "gold"}}}}));
    assert_eq!(v["status"], "needs_choice");
    assert_eq!(v["semantic"], "absent", "{v}");
    assert_eq!(v["source"]["trust"], "verified", "{v}");
    // `overview` always carries both whole.
    let v = s.ok("overview", json!({}));
    assert_eq!(v["source"]["layers"], full["layers"], "{v}");
    assert_eq!(v["source"]["id"], full["id"], "{v}");
    assert!(v["semantic"].as_str().unwrap().len() > 20, "{v}");
    // --full-source: every answer whole, as before.
    let mut whole = Server::start(&signed, &["--full-source"]);
    whole.initialize();
    let v = whole.ok("query", json!({"model": "site", "count_only": true}));
    assert_eq!(v["source"]["layers"][0]["trust"], "verified", "{v}");
    // A caller that never initialised gets the block whole on its first
    // answer, then in brief.
    let mut cold = Server::start(&signed, &[]);
    let v = cold.ok("query", json!({"model": "site", "count_only": true}));
    assert!(v["source"]["layers"].is_array(), "{v}");
    let v = cold.ok("query", json!({"model": "site", "count_only": true}));
    assert_eq!(
        v["source"],
        json!({"id": full["id"], "trust": "verified"}),
        "{v}"
    );

    // An UNSIGNED head: the block is whole in every single answer, whatever
    // was sent before. `semantic` (which is not about trust) is still cut.
    let mut u = Server::start(base(), &[]);
    let init = u.initialize();
    assert_eq!(
        init["result"]["_meta"]["source"]["layers"][0]["trust"], "unsigned",
        "{init}"
    );
    for _ in 0..3 {
        let v = u.ok("query", json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": "gold"}}}}));
        assert_eq!(
            v["source"]["layers"][0]["trust"], "unsigned",
            "never abbreviated: {v}"
        );
        assert!(
            v["source"]["layers"][0]["snapshot"].is_string() && v["source"].get("trust").is_none(),
            "{v}"
        );
        assert_eq!(v["semantic"], "absent", "{v}");
    }
}
