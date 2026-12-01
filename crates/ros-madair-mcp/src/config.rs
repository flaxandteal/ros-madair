// SPDX-License-Identifier: AGPL-3.0-or-later
//! Command line and environment.
//!
//! ```text
//! ros-madair-mcp --layer <dir> [--layer <dir> …] --graphs <dir> [--graphs <dir> …]
//!                [--strict --signer <z6Mk…> …] [--lang en,ga] [--expansion <file.json>]
//!                [--vectors-model <dir> [--vectors-threads <n>]]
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
//! | `--vectors-model <dir>` | `RM_MCP_VECTORS_MODEL` | the embedding model directory (`model.onnx`, `tokenizer.json`, `rm-embed.json`) for the semantic channel; needs a build with the `vectors` feature. Read by [`vectors`], not [`parse`] |
//! | `--vectors-threads <n>` | `RM_MCP_VECTORS_THREADS` | model threads (default: the runtime's choice) |
//! | `--full-source` | `RM_MCP_FULL_SOURCE=1` | every answer carries the whole `source` / `semantic` block (default: while every layer is verified, in full once and when changed, else its id; always in full while a layer is not verified). Read by [`full_source`] |
//! | `--base-form-hint on\|off\|auto` | `RM_MCP_BASE_FORM_HINT` | ask the calling model to send the dictionary form of a name beside the form it wrote. `auto` (default): only when the head's labels or strings are in a language that inflects (see `lang`). Read by [`base_form_hint`] |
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
       [--vectors-model <dir> [--vectors-threads <n>]]\n\
       [--memory <dir> [--memory-key <file>]] [--full-source] [--base-form-hint on|off|auto]\n\
env:   RM_MCP_LAYERS, RM_MCP_GRAPHS (':'-separated), RM_MCP_STRICT=1, RM_MCP_SIGNERS (','-separated),\n\
       RM_MCP_LANG, RM_MCP_EXPANSION, RM_MCP_VECTORS_MODEL, RM_MCP_VECTORS_THREADS,\n\
       RM_MCP_MEMORY, RM_MCP_MEMORY_KEY, RM_MCP_FULL_SOURCE=1, RM_MCP_BASE_FORM_HINT\n\
--base-form-hint asks the caller to send names and search words as [as written, dictionary form]. auto (the\n\
default) does so only when the head's labels or strings are tagged with a language that inflects.\n\
--full-source sends the whole \"source\" (and \"semantic\") block with every answer. By default, while every\n\
layer is verified, it is sent in full once (initialize, overview, and again when it changes) and otherwise\n\
as its id; while any layer is not verified it is always sent in full.\n\
--memory makes the server writable: it gains the `remember` tool, which keeps a per-player layer\n\
in that directory (signed with --memory-key when given). Without it the server is read-only.\n\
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

/// The semantic channel's configuration: which model directory, how many
/// threads. Separate from [`Config`] because the channel is optional and is
/// turned on after the session opens ([`crate::session::Session::enable_vectors`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VectorsConfig {
    /// `None` = no model: the server is lexical only.
    pub model: Option<PathBuf>,
    /// 0 = the runtime's choice.
    pub threads: usize,
}

/// Read `--vectors-model` / `--vectors-threads` (or their environment
/// variables) out of the same arguments [`parse`] takes.
pub fn vectors(args: &[String], env: &dyn Fn(&str) -> Option<String>) -> Result<VectorsConfig, String> {
    let (mut model, mut threads): (Option<String>, Option<String>) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--vectors-model" => model = Some(it.next().cloned().ok_or("--vectors-model needs a directory")?),
            "--vectors-threads" => threads = Some(it.next().cloned().ok_or("--vectors-threads needs a number")?),
            _ => {}
        }
    }
    let model = model.or_else(|| env("RM_MCP_VECTORS_MODEL")).filter(|m| !m.trim().is_empty());
    let threads = threads.or_else(|| env("RM_MCP_VECTORS_THREADS"));
    let threads = match threads {
        Some(t) => t.trim().parse::<usize>().map_err(|_| format!("--vectors-threads: '{t}' is not a number"))?,
        None => 0,
    };
    Ok(VectorsConfig {
        model: model.map(PathBuf::from),
        threads,
    })
}

/// Where the server may write, if anywhere.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MemoryConfig {
    /// `None` = read-only: no `remember` tool.
    pub dir: Option<PathBuf>,
    /// The key the memory layer is signed with; `None` = it is left unsigned.
    pub key: Option<PathBuf>,
}

/// Read `--memory` / `--memory-key` (or their environment variables) out of
/// the same arguments [`parse`] takes.
pub fn memory(args: &[String], env: &dyn Fn(&str) -> Option<String>) -> Result<MemoryConfig, String> {
    let (mut dir, mut key): (Option<String>, Option<String>) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--memory" => dir = Some(it.next().cloned().ok_or("--memory needs a directory")?),
            "--memory-key" => key = Some(it.next().cloned().ok_or("--memory-key needs a key file")?),
            _ => {}
        }
    }
    let dir = dir.or_else(|| env("RM_MCP_MEMORY")).filter(|d| !d.trim().is_empty());
    let key = key.or_else(|| env("RM_MCP_MEMORY_KEY")).filter(|k| !k.trim().is_empty());
    if key.is_some() && dir.is_none() {
        return Err("--memory-key was given without --memory".into());
    }
    Ok(MemoryConfig { dir: dir.map(PathBuf::from), key: key.map(PathBuf::from) })
}

/// `--full-source` / `RM_MCP_FULL_SOURCE=1`: every answer carries the whole
/// `source` and `semantic` blocks, not their brief forms (see `protocol`).
pub fn full_source(args: &[String], env: &dyn Fn(&str) -> Option<String>) -> bool {
    args.iter().any(|a| a == "--full-source")
        || env("RM_MCP_FULL_SOURCE").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

/// `--base-form-hint on|off|auto` / `RM_MCP_BASE_FORM_HINT`: see [`crate::lang`].
pub fn base_form_hint(args: &[String], env: &dyn Fn(&str) -> Option<String>) -> Result<crate::lang::HintMode, String> {
    let mut given: Option<String> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--base-form-hint" {
            given = Some(it.next().cloned().ok_or("--base-form-hint needs on, off or auto")?);
        }
    }
    match given.or_else(|| env("RM_MCP_BASE_FORM_HINT")) {
        Some(v) => crate::lang::HintMode::parse(&v),
        None => Ok(crate::lang::HintMode::Auto),
    }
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
            // Read by `full_source`.
            "--full-source" => {}
            "--lang" => lang = Some(value("--lang")?),
            "--expansion" => expansion = Some(value("--expansion")?),
            // The semantic channel's flags are read by `vectors`; here they
            // are only stepped over.
            "--vectors-model" | "--vectors-threads" | "--memory" | "--memory-key" | "--base-form-hint" => {
                value(a)?;
            }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lang::HintMode;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn base_form_hint_flag_and_environment() {
        let none = |_: &str| None;
        assert_eq!(base_form_hint(&args(&[]), &none), Ok(HintMode::Auto));
        assert_eq!(base_form_hint(&args(&["--base-form-hint", "on"]), &none), Ok(HintMode::On));
        assert_eq!(base_form_hint(&args(&["--base-form-hint", "off"]), &none), Ok(HintMode::Off));
        assert!(base_form_hint(&args(&["--base-form-hint"]), &none).is_err());
        assert!(base_form_hint(&args(&["--base-form-hint", "sometimes"]), &none).is_err());
        let env = |k: &str| (k == "RM_MCP_BASE_FORM_HINT").then(|| "off".to_string());
        assert_eq!(base_form_hint(&args(&[]), &env), Ok(HintMode::Off));
        // The flag wins over the environment.
        assert_eq!(base_form_hint(&args(&["--base-form-hint", "auto"]), &env), Ok(HintMode::Auto));
        // `parse` steps over the flag and its value.
        let parsed = parse(&args(&["--layer", "/x", "--graphs", "/g", "--base-form-hint", "on"]), &none);
        assert!(parsed.is_ok(), "{:?}", parsed.err());
    }
}
