// SPDX-License-Identifier: AGPL-3.0-or-later
//! Command line and environment.
//!
//! ```text
//! ros-madair-mcp --layer <dir> [--layer <dir> …] --graphs <dir> [--graphs <dir> …]
//!                [--strict --signer <z6Mk…> …] [--lang en,ga] [--expansion <file.json>]
//! ```
//!
//! | flag | environment | meaning |
//! |---|---|---|
//! | `--layer <dir>` (repeat, base first) | `RM_MCP_LAYERS` (`:`-separated) | head / overlay / slice directories |
//! | `--graphs <dir or file>` (repeat) | `RM_MCP_GRAPHS` (`:`-separated) | model graphs (`*.json`) |
//! | `--strict` | `RM_MCP_STRICT=1` | refuse unsigned layers and layers with no manifest |
//! | `--signer <key>` (repeat) | `RM_MCP_SIGNERS` (`,`-separated) | pinned publisher keys (multibase `z6Mk…`); implies `--strict` |
//! | `--lang <a,b>` | `RM_MCP_LANG` | display languages, best first (default `en`) |
//! | `--expansion <file>` | `RM_MCP_EXPANSION` | JSON `{"sub_classes": {...}, "sub_properties": {...}, "inverse_properties": {...}}` |
//!
//! Flags win over the environment. Without `--strict` the reader's permissive
//! policy applies: only a layer proven altered is refused.

use std::collections::HashMap;
use std::path::PathBuf;

use ros_madair_duck::{OntologyExpansion, SignerKey, TrustPolicy};
use serde_json::Value;

use crate::session::Config;

pub const USAGE: &str = "usage: ros-madair-mcp --layer <dir> [--layer <dir> …] --graphs <dir> [--graphs <dir> …]\n\
       [--strict] [--signer <z6Mk…> …] [--lang en,ga] [--expansion <file.json>]\n\
env:   RM_MCP_LAYERS, RM_MCP_GRAPHS (':'-separated), RM_MCP_STRICT=1, RM_MCP_SIGNERS (','-separated),\n\
       RM_MCP_LANG, RM_MCP_EXPANSION\n\
An MCP server over stdio (newline-delimited JSON-RPC). Logs go to stderr.";

fn lists(v: &Value, key: &str) -> Result<HashMap<String, Vec<String>>, String> {
    let mut out = HashMap::new();
    if let Some(o) = v.get(key).and_then(Value::as_object) {
        for (k, list) in o {
            let items = list
                .as_array()
                .ok_or_else(|| format!("expansion: {key}.{k} must be a list of strings"))?
                .iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect();
            out.insert(k.clone(), items);
        }
    }
    Ok(out)
}

pub fn parse_expansion(text: &str) -> Result<OntologyExpansion, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("expansion: {e}"))?;
    let mut inverse = HashMap::new();
    if let Some(o) = v.get("inverse_properties").and_then(Value::as_object) {
        for (k, x) in o {
            if let Some(s) = x.as_str() {
                inverse.insert(k.clone(), s.to_string());
            }
        }
    }
    Ok(OntologyExpansion {
        sub_properties: lists(&v, "sub_properties")?,
        sub_classes: lists(&v, "sub_classes")?,
        inverse_properties: inverse,
    })
}

/// Parse `args` (without the program name), falling back to `env`.
pub fn parse(args: &[String], env: &dyn Fn(&str) -> Option<String>) -> Result<Config, String> {
    let (mut layers, mut graphs, mut signers): (Vec<PathBuf>, Vec<PathBuf>, Vec<String>) = (vec![], vec![], vec![]);
    let (mut strict, mut lang, mut expansion): (bool, Option<String>, Option<String>) = (false, None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |flag: &str| it.next().cloned().ok_or_else(|| format!("{flag} needs a value\n{USAGE}"));
        match a.as_str() {
            "--layer" | "-l" => layers.push(value("--layer")?.into()),
            "--graphs" | "-g" => graphs.push(value("--graphs")?.into()),
            "--signer" => signers.push(value("--signer")?),
            "--strict" => strict = true,
            "--lang" => lang = Some(value("--lang")?),
            "--expansion" => expansion = Some(value("--expansion")?),
            "--help" | "-h" => return Err(USAGE.to_string()),
            other => return Err(format!("unknown argument '{other}'\n{USAGE}")),
        }
    }
    let split = |s: String, sep: char| -> Vec<String> {
        s.split(sep).map(str::trim).filter(|x| !x.is_empty()).map(String::from).collect()
    };
    if layers.is_empty() {
        layers = env("RM_MCP_LAYERS").map(|s| split(s, ':')).unwrap_or_default().into_iter().map(PathBuf::from).collect();
    }
    if graphs.is_empty() {
        graphs = env("RM_MCP_GRAPHS").map(|s| split(s, ':')).unwrap_or_default().into_iter().map(PathBuf::from).collect();
    }
    if signers.is_empty() {
        signers = env("RM_MCP_SIGNERS").map(|s| split(s, ',')).unwrap_or_default();
    }
    strict |= env("RM_MCP_STRICT").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let lang = lang.or_else(|| env("RM_MCP_LANG"));
    let expansion = expansion.or_else(|| env("RM_MCP_EXPANSION"));
    if layers.is_empty() {
        return Err(format!("no layer given\n{USAGE}"));
    }
    if graphs.is_empty() {
        return Err(format!("no model graphs given\n{USAGE}"));
    }
    let policy = if !signers.is_empty() {
        let keys = signers
            .iter()
            .map(|k| SignerKey::from_multibase(k).or_else(|_| SignerKey::from_base64(k)).map_err(|e| format!("--signer {k}: {e}")))
            .collect::<Result<Vec<_>, _>>()?;
        TrustPolicy::strict(keys)
    } else if strict {
        TrustPolicy::strict_any_signer()
    } else {
        TrustPolicy::permissive()
    };
    let expansion = match expansion {
        Some(path) => parse_expansion(&std::fs::read_to_string(&path).map_err(|e| format!("reading {path}: {e}"))?)?,
        None => OntologyExpansion::default(),
    };
    Ok(Config {
        layers,
        graphs,
        policy,
        languages: lang.map(|l| split(l, ',')).unwrap_or_default(),
        expansion,
    })
}
