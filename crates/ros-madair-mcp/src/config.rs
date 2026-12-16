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
//! | `--memory-fields on\|off` | `RM_MCP_MEMORY_FIELDS` | with `--memory`: whether `overview` lists every readable model's fields (type, one or several, writable) under `memory.fields`. Default `on`; turn it `off` for a head with very many models. Read by [`memory`] |
//! | `--memory-text-cap <chars>` | `RM_MCP_MEMORY_TEXT_CAP` | EXPERIMENTAL. With `--memory`: `remember` refuses free text longer than this (a string field's value, a `note`, a new record's `description`). Default: no cap. Read by [`memory`] |
//! | `--memory-name-cap <chars>` | `RM_MCP_MEMORY_NAME_CAP` | EXPERIMENTAL. The separate limit for a record's NAME while the text cap is on (default 60). Read by [`memory`] |
//! | `--branches <dir>` | `RM_MCP_BRANCHES` | with `--memory`: the branch library the base publishes, a directory of branch graph files (`*.json`, one branch each). The server gains the `graft` tool. Needs `--ontology`. Read by [`branches`] |
//! | `--ontology <file>` (repeat, base first) | `RM_MCP_ONTOLOGY` (`:`-separated) | the base's ontology as RDFS/XML. Its class and property hierarchy and its declared inverses are added to the expansion (a class or property in a query also matches what the ontology places beneath it), with or without a branch library; every branch of the library, and every graft, is validated against it. With `--memory` the server gains the `extend` tool (one field or field group added to a model in the memory layer, checked against the ontology), with or without a library. Read by [`branches`] |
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
       [--memory <dir> [--memory-key <file>] [--memory-name <name>] [--memory-fields on|off]\n\
        [--memory-text-cap <chars> [--memory-name-cap <chars>]]]\n\
       [--cut-memory-to <new dir> [--cut-for <tiered layer dir> …] [--cut-exclude-models <id,…>]\n\
        [--cut-exclude-nodegroups <id,…>] [--cut-tier-name <name>] [--cut-key <file>]]\n\
       [--ontology <rdfs file> [--ontology <rdfs file> …]] [--branches <dir>]\n\
       [--full-source] [--base-form-hint on|off|auto]\n\
env:   RM_MCP_LAYERS, RM_MCP_GRAPHS (':'-separated), RM_MCP_STRICT=1, RM_MCP_SIGNERS (','-separated),\n\
       RM_MCP_LANG, RM_MCP_EXPANSION, RM_MCP_VECTORS_MODEL, RM_MCP_VECTORS_THREADS,\n\
       RM_MCP_MEMORY, RM_MCP_MEMORY_KEY, RM_MCP_MEMORY_FIELDS, RM_MCP_MEMORY_TEXT_CAP, RM_MCP_MEMORY_NAME_CAP,\n\
       RM_MCP_BRANCHES, RM_MCP_ONTOLOGY (':'-separated), RM_MCP_FULL_SOURCE=1, RM_MCP_BASE_FORM_HINT\n\
--base-form-hint asks the caller to send names and search words as [as written, dictionary form]. auto (the\n\
default) does so only when the head's labels or strings are tagged with a language that inflects.\n\
--full-source sends the whole \"source\" (and \"semantic\") block with every answer. By default, while every\n\
layer is verified, it is sent in full once (initialize, overview, and again when it changes) and otherwise\n\
as its id; while any layer is not verified it is always sent in full.\n\
--memory makes the server writable: it gains the `remember` tool, which keeps a per-player layer\n\
in that directory (signed with --memory-key when given). Without it the server is read-only.\n\
--memory-name <name> (RM_MCP_MEMORY_NAME) declares the layer's display name: it is kept in the directory and\n\
signed into the layer, and is how the layer is named to anyone who reads it stacked with others (NAME@KEY).\n\
A layer given with --layer is read only; where it is an agent's memory layer, answers mark what comes from it\n\
\"remembered\" with its label, its notes and, where values compete, their times.\n\
--memory-fields on|off (default on): `overview` lists every readable model's fields, with type, whether\n\
one or several, and whether writable, so a caller can choose a field without asking. Turn it off for a\n\
head with very many models.\n\
--memory-text-cap <chars> is EXPERIMENTAL (default: no cap): `remember` refuses free text longer than\n\
that (a text field's value, a \"note\", a new record's \"description\") and tells the caller to use a\n\
structured field. A record's NAME has its own limit, --memory-name-cap (default 60).\n\
--branches <dir> (with --memory and --ontology) is the branch library the base publishes: the server gains\n\
`graft`, which adds one of its branches to a model in the memory layer. Every branch is checked once against\n\
the ontology (--ontology: RDFS/XML, base first) and one that fails is not offered; `overview` says why.\n\
--ontology alone (no library) is allowed: the ontology's class and property hierarchy then widens what a\n\
class or property in a query matches (a class also matches the classes beneath it); --expansion adds to it.\n\
With --memory, --ontology (a library or none) also gives `extend`: it adds ONE field or field group to a\n\
model in the memory layer, for what fits no field and no branch, checked against the ontology. A memory whose\n\
journal names an extension is not attached without the ontology, or when the ids it replays to have changed.\n\
A memory whose journal names a graft is not attached unless the library still has that branch, unchanged.\n\
The ontology must be the one the base was built against: at start the base's own models are checked against\n\
it, and where they disagree NOTHING is grafted or extended (`overview` and stderr say what disagrees). A class is a\n\
LITERAL (a value: valid only under a property whose range is rdfs:Literal) when it is a subclass of\n\
rdfs:Literal. When the ontology defines the CIDOC CRM namespace, the six CRM primitive value classes\n\
(E62_String …) the published RDFS leaves out are literal classes: alizarin declares them, with no switch.\n\
--cut-memory-to <new dir> (with --memory) does not serve: it writes to <new dir> a copy of the memory layer CUT\n\
FOR A TIER, prints what it left out, and exits. The copy is one head that holds nothing the tier withholds in any\n\
of its files and declares the tier's exclusions; it carries no journal. It is the only form of a memory layer to\n\
hand to a reader under that tier: a layer written over the full base holds whatever its writer read. The tier is\n\
what the --cut-for layers declare (give the tiered head the copy will be read over: base records are then\n\
restated as that head shows them, and facts about records it does not show are left out) plus\n\
--cut-exclude-models / --cut-exclude-nodegroups. The copy is a new head: signed with --cut-key when given (the key\n\
of whoever cuts), otherwise unsigned. Run it over the stack the memory was written over.\n\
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
pub fn vectors(
    args: &[String],
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<VectorsConfig, String> {
    let (mut model, mut threads): (Option<String>, Option<String>) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--vectors-model" => {
                model = Some(
                    it.next()
                        .cloned()
                        .ok_or("--vectors-model needs a directory")?,
                )
            }
            "--vectors-threads" => {
                threads = Some(
                    it.next()
                        .cloned()
                        .ok_or("--vectors-threads needs a number")?,
                )
            }
            _ => {}
        }
    }
    let model = model
        .or_else(|| env("RM_MCP_VECTORS_MODEL"))
        .filter(|m| !m.trim().is_empty());
    let threads = threads.or_else(|| env("RM_MCP_VECTORS_THREADS"));
    let threads = match threads {
        Some(t) => t
            .trim()
            .parse::<usize>()
            .map_err(|_| format!("--vectors-threads: '{t}' is not a number"))?,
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
    /// `--memory-fields`: `overview` carries the field list. `None` = not said
    /// (the session's default, on).
    pub fields: Option<bool>,
    /// `--memory-text-cap` (EXPERIMENTAL): the longest free text `remember`
    /// takes, in characters. `None` = no cap.
    pub text_cap: Option<usize>,
    /// `--memory-name-cap` (EXPERIMENTAL): the limit for a record's name
    /// while the text cap is on. `None` = the session's default.
    pub name_cap: Option<usize>,
    /// `--memory-name`: the display name the memory layer declares (it goes
    /// into the layer's label wherever the layer is read). `None` = the name
    /// the directory already declares, if any.
    pub name: Option<String>,
}

/// Read `--memory` / `--memory-key` / `--memory-fields` / `--memory-text-cap`
/// / `--memory-name-cap` (or their environment variables) out of the same
/// arguments [`parse`] takes.
pub fn memory(
    args: &[String],
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<MemoryConfig, String> {
    let (mut dir, mut key): (Option<String>, Option<String>) = (None, None);
    let mut name: Option<String> = None;
    let (mut fields, mut text_cap, mut name_cap): (Option<String>, Option<String>, Option<String>) =
        (None, None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--memory" => dir = Some(it.next().cloned().ok_or("--memory needs a directory")?),
            "--memory-key" => {
                key = Some(it.next().cloned().ok_or("--memory-key needs a key file")?)
            }
            "--memory-name" => name = Some(it.next().cloned().ok_or("--memory-name needs a name")?),
            "--memory-fields" => {
                fields = Some(
                    it.next()
                        .cloned()
                        .ok_or("--memory-fields needs on or off")?,
                )
            }
            "--memory-text-cap" => {
                text_cap = Some(
                    it.next()
                        .cloned()
                        .ok_or("--memory-text-cap needs a number of characters")?,
                )
            }
            "--memory-name-cap" => {
                name_cap = Some(
                    it.next()
                        .cloned()
                        .ok_or("--memory-name-cap needs a number of characters")?,
                )
            }
            _ => {}
        }
    }
    let said = |flag: Option<String>, var: &str| {
        flag.or_else(|| env(var)).filter(|d| !d.trim().is_empty())
    };
    let dir = said(dir, "RM_MCP_MEMORY");
    let key = said(key, "RM_MCP_MEMORY_KEY");
    let name = said(name, "RM_MCP_MEMORY_NAME");
    let fields = match said(fields, "RM_MCP_MEMORY_FIELDS").map(|v| v.trim().to_ascii_lowercase()) {
        None => None,
        Some(v) if ["on", "1", "true"].contains(&v.as_str()) => Some(true),
        Some(v) if ["off", "0", "false"].contains(&v.as_str()) => Some(false),
        Some(v) => return Err(format!("--memory-fields: '{v}' is neither on nor off")),
    };
    let chars = |flag: &str, v: Option<String>| -> Result<Option<usize>, String> {
        match v {
            None => Ok(None),
            Some(v) => match v.trim().parse::<usize>() {
                Ok(n) if n > 0 => Ok(Some(n)),
                _ => Err(format!(
                    "{flag}: '{v}' is not a number of characters (1 or more)"
                )),
            },
        }
    };
    let text_cap = chars(
        "--memory-text-cap",
        said(text_cap, "RM_MCP_MEMORY_TEXT_CAP"),
    )?;
    let name_cap = chars(
        "--memory-name-cap",
        said(name_cap, "RM_MCP_MEMORY_NAME_CAP"),
    )?;
    if dir.is_none() {
        for (given, flag) in [
            (key.is_some(), "--memory-key"),
            (name.is_some(), "--memory-name"),
            (fields.is_some(), "--memory-fields"),
            (text_cap.is_some(), "--memory-text-cap"),
        ] {
            if given {
                return Err(format!("{flag} was given without --memory"));
            }
        }
    }
    if name_cap.is_some() && text_cap.is_none() {
        return Err("--memory-name-cap was given without --memory-text-cap".into());
    }
    Ok(MemoryConfig {
        dir: dir.map(PathBuf::from),
        key: key.map(PathBuf::from),
        fields,
        text_cap,
        name_cap,
        name,
    })
}

/// The branch library, if any: where it is and what it is validated against.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BranchConfig {
    /// `None` = no library: no `graft` tool.
    pub dir: Option<PathBuf>,
    /// The base's ontology, RDFS/XML files, base first.
    pub ontology: Vec<PathBuf>,
}

/// Read `--branches` / `--ontology` (or their environment variables) out of
/// the same arguments [`parse`] takes. A library without an ontology is an
/// error (nothing unvalidated is offered), and so is either without
/// `--memory` (a graft is a write to the memory layer).
pub fn branches(
    args: &[String],
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<BranchConfig, String> {
    let (mut dir, mut ontology): (Option<String>, Vec<String>) = (None, Vec::new());
    let mut memory = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--branches" => dir = Some(it.next().cloned().ok_or("--branches needs a directory")?),
            "--ontology" => {
                ontology.push(it.next().cloned().ok_or("--ontology needs an RDFS file")?)
            }
            "--memory" => memory = true,
            _ => {}
        }
    }
    let dir = dir
        .or_else(|| env("RM_MCP_BRANCHES"))
        .filter(|d| !d.trim().is_empty());
    if ontology.is_empty() {
        ontology = env("RM_MCP_ONTOLOGY")
            .map(|s| {
                s.split(':')
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
    }
    memory |= env("RM_MCP_MEMORY").is_some_and(|m| !m.trim().is_empty());
    if let (Some(_), true) = (&dir, ontology.is_empty()) {
        return Err("--branches was given without --ontology: a branch is offered only when every class and property in it has been checked against the base's ontology".into());
    }
    if dir.is_some() && !memory {
        return Err("--branches was given without --memory".into());
    }
    Ok(BranchConfig {
        dir: dir.map(PathBuf::from),
        ontology: ontology.into_iter().map(PathBuf::from).collect(),
    })
}

/// `--full-source` / `RM_MCP_FULL_SOURCE=1`: every answer carries the whole
/// `source` and `semantic` blocks, not their brief forms (see `protocol`).
pub fn full_source(args: &[String], env: &dyn Fn(&str) -> Option<String>) -> bool {
    args.iter().any(|a| a == "--full-source")
        || env("RM_MCP_FULL_SOURCE").is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

/// `--base-form-hint on|off|auto` / `RM_MCP_BASE_FORM_HINT`: see [`crate::lang`].
pub fn base_form_hint(
    args: &[String],
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<crate::lang::HintMode, String> {
    let mut given: Option<String> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--base-form-hint" {
            given = Some(
                it.next()
                    .cloned()
                    .ok_or("--base-form-hint needs on, off or auto")?,
            );
        }
    }
    match given.or_else(|| env("RM_MCP_BASE_FORM_HINT")) {
        Some(v) => crate::lang::HintMode::parse(&v),
        None => Ok(crate::lang::HintMode::Auto),
    }
}

/// `--cut-memory-to` and its companions: cut the memory layer for a tier
/// instead of serving ([`crate::session::Session::cut_memory`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CutConfig {
    /// The new directory the cut head is written to; `None` = serve.
    pub out: Option<PathBuf>,
    /// `--cut-for`: the layers the copy will be read over.
    pub below: Vec<PathBuf>,
    pub exclude_models: Vec<String>,
    pub exclude_nodegroups: Vec<String>,
    pub tier_name: Option<String>,
    /// `--cut-key`: the key the copy is signed with.
    pub key: Option<PathBuf>,
}

/// Read `--cut-memory-to` / `--cut-for` / `--cut-exclude-models` /
/// `--cut-exclude-nodegroups` / `--cut-tier-name` / `--cut-key` out of the
/// same arguments [`parse`] takes. Flags only: a cut is one deliberate run.
pub fn cut(args: &[String]) -> Result<CutConfig, String> {
    let mut c = CutConfig::default();
    let mut memory = false;
    let mut any = None;
    let list = |v: String| -> Vec<String> {
        v.split(',')
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(String::from)
            .collect()
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |flag: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        match a.as_str() {
            "--memory" => memory = true,
            "--cut-memory-to" => c.out = Some(value(a)?.into()),
            "--cut-for" => c.below.push(value(a)?.into()),
            "--cut-exclude-models" => c.exclude_models.extend(list(value(a)?)),
            "--cut-exclude-nodegroups" => c.exclude_nodegroups.extend(list(value(a)?)),
            "--cut-tier-name" => c.tier_name = Some(value(a)?),
            "--cut-key" => c.key = Some(value(a)?.into()),
            _ => continue,
        }
        if a.starts_with("--cut-") && a != "--cut-memory-to" {
            any = Some(a.clone());
        }
    }
    match (&c.out, any) {
        (None, Some(flag)) => Err(format!("{flag} was given without --cut-memory-to")),
        (Some(_), _) if !memory => Err("--cut-memory-to was given without --memory".into()),
        (Some(_), _) if c.below.is_empty() && c.exclude_models.is_empty() && c.exclude_nodegroups.is_empty() => {
            Err("--cut-memory-to needs a tier: --cut-for <tiered layer dir>, --cut-exclude-models or --cut-exclude-nodegroups".into())
        }
        _ => Ok(c),
    }
}

/// Parse `args` (without the program name), falling back to `env`.
pub fn parse(args: &[String], env: &dyn Fn(&str) -> Option<String>) -> Result<Config, String> {
    let (mut layers, mut graphs, mut signers): (Vec<PathBuf>, Vec<PathBuf>, Vec<String>) =
        (vec![], vec![], vec![]);
    let (mut strict, mut lang, mut expansion): (bool, Option<String>, Option<String>) =
        (false, None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |flag: &str| {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{flag} needs a value\n{USAGE}"))
        };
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
            "--vectors-model"
            | "--vectors-threads"
            | "--memory"
            | "--memory-key"
            | "--memory-name"
            | "--memory-fields"
            | "--memory-text-cap"
            | "--memory-name-cap"
            | "--base-form-hint"
            | "--branches"
            | "--ontology"
            | "--cut-memory-to"
            | "--cut-for"
            | "--cut-exclude-models"
            | "--cut-exclude-nodegroups"
            | "--cut-tier-name"
            | "--cut-key" => {
                value(a)?;
            }
            "--help" | "-h" => return Err(USAGE.to_string()),
            other => return Err(format!("unknown argument '{other}'\n{USAGE}")),
        }
    }
    let split = |s: String, sep: char| -> Vec<String> {
        s.split(sep)
            .map(str::trim)
            .filter(|x| !x.is_empty())
            .map(String::from)
            .collect()
    };
    if layers.is_empty() {
        layers = env("RM_MCP_LAYERS")
            .map(|s| split(s, ':'))
            .unwrap_or_default()
            .into_iter()
            .map(PathBuf::from)
            .collect();
    }
    if graphs.is_empty() {
        graphs = env("RM_MCP_GRAPHS")
            .map(|s| split(s, ':'))
            .unwrap_or_default()
            .into_iter()
            .map(PathBuf::from)
            .collect();
    }
    if signers.is_empty() {
        signers = env("RM_MCP_SIGNERS")
            .map(|s| split(s, ','))
            .unwrap_or_default();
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
            .map(|k| {
                SignerKey::from_multibase(k)
                    .or_else(|_| SignerKey::from_base64(k))
                    .map_err(|e| format!("--signer {k}: {e}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        TrustPolicy::strict(keys)
    } else if strict {
        TrustPolicy::strict_any_signer()
    } else {
        TrustPolicy::permissive()
    };
    let expansion = match expansion {
        Some(path) => parse_expansion(
            &std::fs::read_to_string(&path).map_err(|e| format!("reading {path}: {e}"))?,
        )?,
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
    fn memory_options_flag_and_environment() {
        let none = |_: &str| None;
        let m = memory(&args(&["--memory", "/m"]), &none).unwrap();
        assert_eq!(
            (m.fields, m.text_cap, m.name_cap),
            (None, None, None),
            "no cap and the default field list unless said"
        );
        let m = memory(
            &args(&[
                "--memory",
                "/m",
                "--memory-fields",
                "off",
                "--memory-text-cap",
                "10",
                "--memory-name-cap",
                "40",
            ]),
            &none,
        )
        .unwrap();
        assert_eq!(
            (m.fields, m.text_cap, m.name_cap),
            (Some(false), Some(10), Some(40))
        );
        let env = |k: &str| match k {
            "RM_MCP_MEMORY" => Some("/m".to_string()),
            "RM_MCP_MEMORY_TEXT_CAP" => Some("12".to_string()),
            "RM_MCP_MEMORY_FIELDS" => Some("on".to_string()),
            _ => None,
        };
        let m = memory(&args(&[]), &env).unwrap();
        assert_eq!(
            (m.fields, m.text_cap, m.name_cap),
            (Some(true), Some(12), None)
        );
        // The flag wins over the environment.
        assert_eq!(
            memory(&args(&["--memory-text-cap", "30"]), &env)
                .unwrap()
                .text_cap,
            Some(30)
        );
        for bad in [
            &["--memory", "/m", "--memory-text-cap", "0"][..],
            &["--memory", "/m", "--memory-text-cap", "ten"],
            &["--memory", "/m", "--memory-fields", "maybe"],
            &["--memory", "/m", "--memory-name-cap", "60"],
            &["--memory-text-cap", "10"],
            &["--memory-fields", "on"],
        ] {
            assert!(memory(&args(bad), &none).is_err(), "{bad:?}");
        }
        // `parse` steps over the flags and their values.
        let parsed = parse(
            &args(&[
                "--layer",
                "/x",
                "--graphs",
                "/g",
                "--memory",
                "/m",
                "--memory-fields",
                "on",
                "--memory-text-cap",
                "10",
                "--memory-name-cap",
                "60",
            ]),
            &none,
        );
        assert!(parsed.is_ok(), "{:?}", parsed.err());
    }

    #[test]
    fn branch_options_flag_and_environment() {
        let none = |_: &str| None;
        assert_eq!(
            branches(&args(&["--memory", "/m"]), &none).unwrap(),
            BranchConfig::default()
        );
        // An ontology without a library is allowed: it widens class and property matching.
        let alone = branches(&args(&["--ontology", "/o"]), &none).unwrap();
        assert_eq!(
            (alone.dir, alone.ontology),
            (None, vec![PathBuf::from("/o")])
        );
        let b = branches(
            &args(&[
                "--memory",
                "/m",
                "--branches",
                "/b",
                "--ontology",
                "/o1",
                "--ontology",
                "/o2",
            ]),
            &none,
        )
        .unwrap();
        assert_eq!(
            (b.dir, b.ontology),
            (
                Some(PathBuf::from("/b")),
                vec![PathBuf::from("/o1"), PathBuf::from("/o2")]
            )
        );
        let env = |k: &str| match k {
            "RM_MCP_MEMORY" => Some("/m".to_string()),
            "RM_MCP_BRANCHES" => Some("/eb".to_string()),
            "RM_MCP_ONTOLOGY" => Some("/e1:/e2".to_string()),
            _ => None,
        };
        let b = branches(&args(&[]), &env).unwrap();
        assert_eq!(
            (b.dir, b.ontology),
            (
                Some(PathBuf::from("/eb")),
                vec![PathBuf::from("/e1"), PathBuf::from("/e2")]
            )
        );
        // The flag wins over the environment.
        assert_eq!(
            branches(&args(&["--branches", "/b"]), &env).unwrap().dir,
            Some(PathBuf::from("/b"))
        );
        for bad in [
            &["--memory", "/m", "--branches", "/b"][..],
            &["--branches", "/b", "--ontology", "/o"],
            &["--memory", "/m", "--branches"],
        ] {
            assert!(branches(&args(bad), &none).is_err(), "{bad:?}");
        }
        // `parse` steps over the flags and their values.
        let parsed = parse(
            &args(&[
                "--layer",
                "/x",
                "--graphs",
                "/g",
                "--memory",
                "/m",
                "--branches",
                "/b",
                "--ontology",
                "/o",
            ]),
            &none,
        );
        assert!(parsed.is_ok(), "{:?}", parsed.err());
    }

    #[test]
    fn base_form_hint_flag_and_environment() {
        let none = |_: &str| None;
        assert_eq!(base_form_hint(&args(&[]), &none), Ok(HintMode::Auto));
        assert_eq!(
            base_form_hint(&args(&["--base-form-hint", "on"]), &none),
            Ok(HintMode::On)
        );
        assert_eq!(
            base_form_hint(&args(&["--base-form-hint", "off"]), &none),
            Ok(HintMode::Off)
        );
        assert!(base_form_hint(&args(&["--base-form-hint"]), &none).is_err());
        assert!(base_form_hint(&args(&["--base-form-hint", "sometimes"]), &none).is_err());
        let env = |k: &str| (k == "RM_MCP_BASE_FORM_HINT").then(|| "off".to_string());
        assert_eq!(base_form_hint(&args(&[]), &env), Ok(HintMode::Off));
        // The flag wins over the environment.
        assert_eq!(
            base_form_hint(&args(&["--base-form-hint", "auto"]), &env),
            Ok(HintMode::Auto)
        );
        // `parse` steps over the flag and its value.
        let parsed = parse(
            &args(&["--layer", "/x", "--graphs", "/g", "--base-form-hint", "on"]),
            &none,
        );
        assert!(parsed.is_ok(), "{:?}", parsed.err());
    }
}
