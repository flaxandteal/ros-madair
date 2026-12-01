// SPDX-License-Identifier: AGPL-3.0-or-later
//! `remember`: the one write tool. A server started with a memory directory
//! (`--memory <dir>`) records facts a caller learns as tiles in a per-player
//! **contributing** overlay stacked over the base it was opened on; a server
//! started without one has no such tool and writes nothing.
//!
//! # The directory
//!
//! ```text
//! <dir>/layer.json       the layer's id namespace (made once)
//! <dir>/journal.jsonl    one line per remembered or forgotten fact: THE source of truth
//! <dir>/src/             the emit input, rebuilt from the journal on every write
//! <dir>/gen-<n>/         the emitted overlay head (one generation kept)
//! <dir>/current          the name of the generation in use
//! <dir>/lock             held for the life of the process: one writer per directory
//! ```
//!
//! A write validates everything first, appends to the journal, re-emits the
//! WHOLE overlay from the journal (`ros_madair_emit::emit_parquet_composing`,
//! mode `contribute`, text index over every string field), signs it when a
//! key was given, switches `current`, and reopens the session's reader on
//! the new stack, so the call that remembered a fact is followed by reads
//! that see it. The head is derived: if the process dies between the journal
//! append and the switch, the next start re-emits.
//!
//! # What a memory layer can and cannot do
//!
//! It **adds**. A remembered tile of a list-valued field group sits beside
//! the base's tiles; a remembered tile of a single-valued field group stands
//! in for the base's (`"replace": true` is required to say so; on a
//! list-valued group the same flag replaces the layer's OWN earlier tiles of
//! that group on the record, and the answer says what it did, by field name,
//! including that the base's entries stay). It can
//! **correct or forget its own facts** (`"replaces"`, `"forget"`: the journal
//! drops them and the overlay is re-emitted without them). It **cannot
//! retract a base fact**: a contributing layer removes nothing below it, and
//! `forget` refuses a tile id that is not its own, saying so.
//!
//! `"list": true` writes nothing: it pages through the layer's own facts
//! (tile id, record, fields, note, when), oldest first.
//!
//! # The tier
//!
//! A fact is refused when its record is of an excluded model, when a field is
//! in an excluded nodegroup, or when a link target is not a record this stack
//! lets the caller read (whether it is absent or excluded is not said). A
//! name is taken, for the subject or for a link target, only when `find`
//! calls it `unique`, and `find` never names an excluded record.
//!
//! # Rumour and canon
//!
//! Every read marks what came from here: see [`Memory::mark`] and the
//! `remembered` keys of `get`, `scene`, `find` and `query`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use ros_madair_emit::{ClusterConfig, TextIndexConfig};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::entity::lookup;
use crate::fields::Want;
use crate::request::{FieldSlot, GuessSpec, Slot, ValueSlot};
use crate::resolve::Resolver;
use crate::session::Session;
use crate::slots::Pick;

/// Facts one call may carry.
pub const MAX_FACTS: usize = 50;
/// The base URI the overlay is emitted under when no base layer states one.
const BASE_URI: &str = "https://example.org/";

/// The record a fact is about, as the overlay's entry row must state it (the
/// topmost entry row wins in a stack, so a layer that adds one tile to a base
/// record restates that record's name and description).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Header {
    pub name: Option<String>,
    pub description: Option<String>,
    /// The record exists only because it was remembered.
    pub created: bool,
}

/// One remembered tile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub tile_id: String,
    pub resource_id: String,
    pub graph_id: String,
    pub nodegroup_id: String,
    /// The tile's data: node id → value, as a tile stores it.
    pub data: Map<String, Value>,
    /// The same, for showing: field alias → the value as it reads.
    pub shown: Map<String, Value>,
    pub header: Header,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Seconds since 1970 when it was remembered.
    pub at: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Line {
    Fact(Fact),
    Forget { tile_id: String, at: u64 },
}

/// What the last write cost.
#[derive(Debug, Clone, Copy, Default)]
pub struct WriteCost {
    pub emit_ms: f64,
    pub sign_ms: f64,
}

/// An attached memory directory.
pub struct Memory {
    dir: PathBuf,
    key: Option<PathBuf>,
    namespace: uuid::Uuid,
    /// The live facts (remembered and not forgotten), in journal order.
    facts: Vec<Fact>,
    generation: u64,
    _lock: fs::File,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn io(what: &str, path: &Path, e: std::io::Error) -> String {
    format!("memory: {what} {}: {e}", path.display())
}

impl Memory {
    /// Attach `dir` (made if absent), take its lock and replay its journal.
    pub fn open(dir: &Path, key: Option<&Path>) -> Result<Memory, String> {
        fs::create_dir_all(dir).map_err(|e| io("cannot create", dir, e))?;
        let lock_path = dir.join("lock");
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .map_err(|e| io("cannot open", &lock_path, e))?;
        if lock.try_lock().is_err() {
            return Err(format!(
                "memory: {} is in use by another server (one writer per memory directory)",
                dir.display()
            ));
        }
        let layer_path = dir.join("layer.json");
        let namespace = match fs::read_to_string(&layer_path) {
            Ok(text) => serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v["namespace"].as_str().and_then(|n| uuid::Uuid::parse_str(n).ok()))
                .ok_or_else(|| format!("memory: {} is not a layer file", layer_path.display()))?,
            Err(_) => {
                let seed = format!(
                    "{}|{}|{}",
                    dir.display(),
                    std::process::id(),
                    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
                );
                let ns = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, seed.as_bytes());
                fs::write(&layer_path, json!({"namespace": ns.to_string(), "what": "a Rós Madair MCP memory layer"}).to_string())
                    .map_err(|e| io("cannot write", &layer_path, e))?;
                ns
            }
        };
        let mut facts: Vec<Fact> = Vec::new();
        let journal = dir.join("journal.jsonl");
        if let Ok(text) = fs::read_to_string(&journal) {
            for (n, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
                let line: Line = serde_json::from_str(line)
                    .map_err(|e| format!("memory: {} line {}: {e}", journal.display(), n + 1))?;
                match line {
                    Line::Fact(f) => {
                        facts.retain(|x| x.tile_id != f.tile_id);
                        facts.push(f);
                    }
                    Line::Forget { tile_id, .. } => facts.retain(|x| x.tile_id != tile_id),
                }
            }
        }
        let generation = fs::read_to_string(dir.join("current"))
            .ok()
            .and_then(|g| g.trim().strip_prefix("gen-").and_then(|n| n.parse().ok()))
            .unwrap_or(0);
        Ok(Memory { dir: dir.to_path_buf(), key: key.map(Path::to_path_buf), namespace, facts, generation, _lock: lock })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn signed(&self) -> bool {
        self.key.is_some()
    }

    pub fn facts(&self) -> &[Fact] {
        &self.facts
    }

    /// The overlay head to stack on the base: `None` while nothing is remembered.
    pub fn layer(&self) -> Option<PathBuf> {
        (!self.facts.is_empty() && self.generation > 0)
            .then(|| self.dir.join(format!("gen-{}", self.generation)))
            .filter(|p| p.join("manifest.json").is_file())
    }

    /// Whether the emitted overlay is behind the journal (a crash between the
    /// two, or a first start on a copied journal).
    fn stale(&self) -> bool {
        self.facts.is_empty() != self.layer().is_none()
            || fs::read_to_string(self.dir.join("emitted")).ok().map(|s| s.trim().to_string())
                != Some(self.fingerprint())
    }

    /// What the emitted overlay was built from.
    fn fingerprint(&self) -> String {
        let text = serde_json::to_string(&self.facts).unwrap_or_default();
        uuid::Uuid::new_v5(&self.namespace, text.as_bytes()).to_string()
    }

    /// What a read says of record `id`: `"record"` when it exists only
    /// because it was remembered, `"facts"` when it is a base record with
    /// remembered facts on it, `None` when nothing here touches it.
    pub fn mark(&self, id: &str) -> Option<&'static str> {
        let mut any = false;
        for f in self.facts.iter().filter(|f| f.resource_id == id) {
            if f.header.created {
                return Some("record");
            }
            any = true;
        }
        any.then_some("facts")
    }

    /// The remembered facts on record `id`, as a read lists them: the tile id
    /// (what `forget` and `replaces` take), the fields, the note.
    pub fn facts_json(&self, id: &str) -> Vec<Value> {
        self.facts
            .iter()
            .filter(|f| f.resource_id == id)
            .map(|f| {
                let mut o = Map::new();
                o.insert("tile".into(), json!(f.tile_id));
                o.insert("fields".into(), Value::Object(f.shown.clone()));
                if let Some(n) = &f.note {
                    o.insert("note".into(), json!(n));
                }
                Value::Object(o)
            })
            .collect()
    }

    /// Whether a value of field `node_id` on record `id` was remembered.
    pub fn holds(&self, id: &str, node_id: &str) -> bool {
        self.facts.iter().any(|f| f.resource_id == id && f.data.contains_key(node_id))
    }

    /// Whether the link from `id` through `node_id` to `target` was remembered.
    pub fn links(&self, id: &str, node_id: &str, target: &str) -> bool {
        self.facts.iter().any(|f| {
            f.resource_id == id && f.data.get(node_id).is_some_and(|v| v.to_string().contains(&format!("\"{target}\"")))
        })
    }

    fn tile_id(&self, resource: &str, nodegroup: &str, data: Option<&Map<String, Value>>) -> String {
        let key = match data {
            // A list-valued group: one tile per distinct value.
            Some(d) => format!("{resource}|{nodegroup}|{}", Value::Object(d.clone())),
            // A single-valued group: one tile, whatever it says.
            None => format!("{resource}|{nodegroup}"),
        };
        uuid::Uuid::new_v5(&self.namespace, key.as_bytes()).to_string()
    }

    fn record_id(&self, graph_id: &str, name: &str) -> String {
        let folded = ros_madair_handlers::text::tokenize(name).join(" ");
        uuid::Uuid::new_v5(&self.namespace, format!("{graph_id}/{folded}").as_bytes()).to_string()
    }

    /// The live facts as they would be after `add` and `forget`.
    fn after(&self, add: &[Fact], forget: &[String]) -> Vec<Fact> {
        let mut facts: Vec<Fact> = self.facts.iter().filter(|x| !forget.contains(&x.tile_id)).cloned().collect();
        for f in add {
            facts.retain(|x| x.tile_id != f.tile_id);
            facts.push(f.clone());
        }
        facts
    }

    /// Emit (and sign) the overlay `facts` make, as the NEXT generation,
    /// without switching to it: nothing the server reads has changed yet.
    /// `None` = no facts, so no overlay. `graphs`: graph id → model graph.
    fn stage(&self, facts: &[Fact], graphs: &HashMap<String, Value>, languages: &[String], base_uri: &str) -> Result<(Option<PathBuf>, WriteCost), String> {
        let mut cost = WriteCost::default();
        if facts.is_empty() {
            return Ok((None, cost));
        }
        let started = Instant::now();
        let src = self.dir.join("src");
        let _ = fs::remove_dir_all(&src);
        fs::create_dir_all(src.join("graphs")).map_err(|e| io("cannot create", &src, e))?;
        let lang = languages.first().map(String::as_str).unwrap_or("en");
        // graph id → record id → (header, tiles), in a stable order.
        let mut by_graph: BTreeMap<&str, BTreeMap<&str, (&Header, Vec<Value>)>> = BTreeMap::new();
        for f in facts {
            let record = by_graph.entry(&f.graph_id).or_default().entry(&f.resource_id).or_insert((&f.header, Vec::new()));
            // The latest header is the one stated.
            record.0 = &f.header;
            record.1.push(json!({
                "tileid": f.tile_id, "nodegroup_id": f.nodegroup_id, "parenttile_id": null,
                "resourceinstance_id": f.resource_id, "sortorder": 0, "provisionaledits": null, "data": f.data,
            }));
        }
        let mut text_by_graph: HashMap<String, ClusterConfig> = HashMap::new();
        for (graph_id, records) in &by_graph {
            let graph = graphs.get(*graph_id).ok_or_else(|| format!("memory: no model graph for {graph_id}"))?;
            let path = src.join("graphs").join(format!("{graph_id}.json"));
            fs::write(&path, json!({"graph": [graph]}).to_string()).map_err(|e| io("cannot write", &path, e))?;
            let resources: Vec<Value> = records
                .iter()
                .map(|(id, (header, tiles))| {
                    let name = header.name.clone().unwrap_or_default();
                    json!({
                        "resourceinstance": {
                            "resourceinstanceid": id, "graph_id": graph_id, "name": name, "legacyid": null,
                            "descriptors": {lang: {"name": name, "description": header.description.clone().unwrap_or_default(), "map_popup": ""}},
                        },
                        "tiles": tiles,
                    })
                })
                .collect();
            let rdir = src.join("resources").join(graph_id);
            fs::create_dir_all(&rdir).map_err(|e| io("cannot create", &rdir, e))?;
            let path = rdir.join("memory.json");
            fs::write(&path, json!({"business_data": {"resources": resources}}).to_string()).map_err(|e| io("cannot write", &path, e))?;
            text_by_graph.insert(
                graph_id.to_string(),
                ClusterConfig { text: Some(TextIndexConfig { all_string_nodes: true, ..Default::default() }), ..Default::default() },
            );
        }
        let out = self.dir.join(format!("gen-{}", self.generation + 1));
        let _ = fs::remove_dir_all(&out);
        ros_madair_emit::emit_parquet_composing(
            &src.to_string_lossy(),
            &out.to_string_lossy(),
            base_uri,
            &ros_madair_handlers::default_registry(),
            &text_by_graph,
            None,
            None,
            None,
            ros_madair_format::ComposeMode::Contribute,
            &mut |_| std::ops::ControlFlow::Continue(()),
        )
        .map_err(|e| format!("memory: emitting the overlay: {e}"))?;
        cost.emit_ms = started.elapsed().as_secs_f64() * 1e3;
        if let Some(key) = &self.key {
            let started = Instant::now();
            ros_madair_emit::sign_head(&out, key).map_err(|e| format!("memory: signing the overlay: {e}"))?;
            cost.sign_ms = started.elapsed().as_secs_f64() * 1e3;
        }
        Ok((Some(out), cost))
    }

    /// Throw a staged generation away (the stack would not open with it).
    fn discard(&self, staged: Option<&Path>) {
        if let Some(dir) = staged {
            let _ = fs::remove_dir_all(dir);
        }
    }

    /// Make a staged generation the one in use: journal the change durably
    /// FIRST (the journal is the truth; the head is derived from it), then
    /// switch `current` and drop the generation it replaces.
    fn commit(&mut self, facts: Vec<Fact>, add: &[Fact], forget: &[String], staged: Option<&Path>) -> Result<(), String> {
        if !add.is_empty() || !forget.is_empty() {
            let path = self.dir.join("journal.jsonl");
            let mut file = fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| io("cannot open", &path, e))?;
            let mut text = String::new();
            for id in forget {
                text.push_str(&serde_json::to_string(&Line::Forget { tile_id: id.clone(), at: now() }).unwrap());
                text.push('\n');
            }
            for f in add {
                text.push_str(&serde_json::to_string(&Line::Fact(f.clone())).unwrap());
                text.push('\n');
            }
            file.write_all(text.as_bytes()).and_then(|_| file.sync_all()).map_err(|e| io("cannot write", &path, e))?;
        }
        self.facts = facts;
        let old = self.generation;
        match staged {
            Some(_) => {
                let tmp = self.dir.join("current.tmp");
                fs::write(&tmp, format!("gen-{}", old + 1)).map_err(|e| io("cannot write", &tmp, e))?;
                fs::rename(&tmp, self.dir.join("current")).map_err(|e| io("cannot switch", &tmp, e))?;
                self.generation = old + 1;
            }
            None => {
                let _ = fs::remove_file(self.dir.join("current"));
            }
        }
        let _ = fs::write(self.dir.join("emitted"), self.fingerprint());
        if old > 0 {
            let _ = fs::remove_dir_all(self.dir.join(format!("gen-{old}")));
        }
        Ok(())
    }
}

// ------------------------------------------------------------- the request

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewRecord {
    pub model: crate::request::ModelSlot,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub allow_duplicate: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum About {
    New { new: NewRecord },
    Record(String),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FactIn {
    pub about: About,
    /// Field (alias or name) → value.
    pub set: Map<String, Value>,
    #[serde(default)]
    pub note: Option<String>,
    /// Required to set a single-valued field group the record already has.
    #[serde(default)]
    pub replace: bool,
    /// A remembered tile this fact stands in for (it is forgotten).
    #[serde(default)]
    pub replaces: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RememberRequest {
    #[serde(default)]
    pub facts: Vec<FactIn>,
    /// Remembered tiles to forget.
    #[serde(default)]
    pub forget: Vec<String>,
    #[serde(default)]
    pub dry_run: bool,
    /// Read back what the layer holds instead of writing: one page of facts.
    #[serde(default)]
    pub list: bool,
    /// `list`: facts per page (default [`LIST_PAGE`], at most [`MAX_FACTS`]).
    #[serde(default)]
    pub limit: Option<u32>,
    /// `list`: facts to skip.
    #[serde(default)]
    pub offset: Option<u32>,
}

/// Facts a `list` page holds when `limit` is not given.
pub const LIST_PAGE: usize = 20;
/// Terms a refusal of an out-of-vocabulary term names.
const NEAREST_NAMED: usize = 3;

/// Seconds since 1970 as `YYYY-MM-DDTHH:MM:SSZ`.
fn iso_utc(at: u64) -> String {
    let (days, rest) = ((at / 86_400) as i64, at % 86_400);
    // Civil date from a day count (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rest / 3_600, rest % 3_600 / 60, rest % 60)
}

/// `remember` with `"list": true`: what the memory layer holds, the layer's
/// own facts only, in the order they were remembered, one page at a time.
fn list(s: &Session, req: &RememberRequest) -> Result<Value, String> {
    let mem = s.memory.as_ref().ok_or("no memory directory")?;
    if !req.facts.is_empty() || !req.forget.is_empty() || req.dry_run {
        return Err("remember: \"list\" reads what is remembered and writes nothing: give it without \"facts\", \"forget\" or \"dry_run\"".into());
    }
    let limit = req.limit.map(|l| l as usize).unwrap_or(LIST_PAGE).clamp(1, MAX_FACTS);
    let offset = req.offset.unwrap_or(0) as usize;
    let total = mem.facts.len();
    let page: Vec<Value> = mem
        .facts
        .iter()
        .skip(offset)
        .take(limit)
        .map(|f| {
            let mut about = Map::new();
            about.insert("id".into(), json!(f.resource_id));
            if let Some(n) = &f.header.name {
                about.insert("name".into(), json!(n));
            }
            about.insert(
                "model".into(),
                json!(s.model_index(&f.graph_id).map(|m| s.models[m].name.clone()).unwrap_or_else(|| f.graph_id.clone())),
            );
            if f.header.created {
                about.insert("new_record".into(), json!(true));
            }
            let mut o = Map::new();
            o.insert("tile".into(), json!(f.tile_id));
            o.insert("about".into(), Value::Object(about));
            o.insert("fields".into(), Value::Object(f.shown.clone()));
            if let Some(n) = &f.note {
                o.insert("note".into(), json!(n));
            }
            o.insert("at".into(), json!(iso_utc(f.at)));
            Value::Object(o)
        })
        .collect();
    let shown = offset.min(total) + page.len();
    let mut out = Map::new();
    out.insert("facts".into(), Value::Array(page));
    out.insert("total".into(), json!(total));
    if total > shown {
        out.insert("more".into(), json!(total - shown));
        out.insert("next_offset".into(), json!(shown));
    }
    out.insert(
        "note".into(),
        json!("your own remembered facts only, oldest first (none of the base's). \"tile\" is what \"forget\" and \"replaces\" take; \"at\" is when it was remembered (UTC)."),
    );
    if !mem.signed() {
        out.insert("unsigned".into(), json!("the memory layer is not signed (no --memory-key)"));
    }
    out.insert("source".into(), s.source(false));
    Ok(Value::Object(out))
}

/// A value that names something: a plain string, or a guess object.
fn value_slot(v: &Value) -> Option<ValueSlot> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(Slot::Exact(s.trim().to_string())),
        Value::Object(o) if o.contains_key("guess") => serde_json::from_value::<GuessSpec>(v.clone()).ok().map(Slot::Guess),
        _ => None,
    }
}

/// One fact, planned: its tiles, the remembered tiles it replaces, and what
/// the answer says of it.
type Planned = (Vec<Fact>, Vec<String>, Value);
/// One field group of a fact: `(nodegroup, node id → value, alias → shown)`.
type Group = (String, Map<String, Value>, Map<String, Value>);

struct Plan {
    facts: Vec<Fact>,
    forget: Vec<String>,
    /// What the answer says of each fact.
    said: Vec<Value>,
}

/// Validate one fact and turn it into tiles (one per field group it sets).
/// `Err` is a refusal; `Ok(None)` means a slot needs the caller's choice (it
/// is in `resolver.log`).
fn plan_fact(s: &Session, mem: &Memory, i: usize, fact: &FactIn, resolver: &mut Resolver, so_far: &[Fact]) -> Result<Option<Planned>, String> {
    let at = format!("facts[{i}]");
    if fact.set.is_empty() {
        return Err(format!("{at}: \"set\" is empty: give at least one field and its value"));
    }
    // The record.
    let (id, m, header, is_new) = match &fact.about {
        About::Record(about) => match crate::scene::subject_of(s, about)? {
            Ok((id, _)) => {
                let entry = s.entries(std::slice::from_ref(&id))?;
                let e = entry.get(&id).ok_or_else(|| format!("{at}: record '{id}' is not readable"))?;
                let m = e.model.ok_or_else(|| format!("{at}: the server has no graph for the record's model"))?;
                let created = mem.mark(&id) == Some("record");
                (id, m, Header { name: e.name.clone(), description: e.description.clone(), created }, false)
            }
            Err(why) => {
                return Err(match why["status"].as_str() {
                    Some("denied") | Some("unreadable") => format!("{at}: {}", why["reason"].as_str().unwrap_or("refused")),
                    Some("unmatched") => format!("{at}: no record '{about}' (to remember a new one, give \"about\": {{\"new\": {{\"model\": …, \"name\": …}}}})"),
                    _ => format!("{at}: '{about}' is not one record ({}): give its id. Nothing was written", why["candidates"]),
                })
            }
        },
        About::New { new } => {
            let name = new.name.trim();
            if name.is_empty() {
                return Err(format!("{at}: a new record needs a name"));
            }
            let picked = crate::fields::resolve_model_with(&s.models, &new.model, &format!("{at}.about.new.model"), &s.params, &s.expansion, Some(&s.semantic), &mut resolver.log)
                .and_then(|p| s.refuse_excluded(p))?;
            let Pick::Done(model) = picked else { return Ok(None) };
            let [m] = model.models[..] else {
                return Err(format!("{at}: a new record needs ONE model; that class names several"));
            };
            let id = mem.record_id(&s.models[m].graph_id, name);
            let mine = mem.mark(&id).is_some() || so_far.iter().any(|f| f.resource_id == id);
            if !mine && !new.allow_duplicate {
                let found = lookup(s, &[name.to_string()], Some(&[m]), 5)?;
                let same: Vec<Value> = found.candidates.iter().filter(|c| c.exact && c.how <= crate::entity::How::Alias).map(|c| c.to_json(s)).collect();
                if !same.is_empty() {
                    return Err(format!(
                        "{at}: a {} named '{name}' already exists: {}. Remember facts about it by its id, or pass \"allow_duplicate\": true for another record of that name",
                        s.models[m].name,
                        Value::Array(same)
                    ));
                }
            }
            let description = new.description.as_ref().map(|d| d.trim().to_string()).filter(|d| !d.is_empty());
            // A record remembered before keeps the name it was given then
            // (the id folds case and spacing; the name does not change with
            // how it is typed the second time).
            let header = match mem.facts.iter().chain(so_far.iter()).find(|f| f.resource_id == id) {
                Some(f) => Header { description: description.or_else(|| f.header.description.clone()), ..f.header.clone() },
                None => Header { name: Some(name.to_string()), description, created: true },
            };
            (id, m, header, true)
        }
    };
    let model = &s.models[m];
    // The fields, grouped by nodegroup: one tile each.
    let mut groups: Vec<Group> = Vec::new();
    let mut pending = false;
    for (key, value) in &fact.set {
        let slot: FieldSlot = serde_json::from_value(json!(key)).map_err(|e| format!("{at}.set: {e}"))?;
        let path = format!("{at}.set.{key}");
        let Pick::Done(pick) = resolver.field(&[m], &slot, Want::Any, &path)? else {
            pending = true;
            continue;
        };
        let (_, f) = pick.fields[0];
        let field = &model.fields[f];
        if let Some(refusal) = s.denied(field) {
            return Err(format!("{path}: {refusal}"));
        }
        let Some(ng) = field.nodegroup.clone() else {
            return Err(format!("{path}: '{}' holds no value", field.reference));
        };
        let nodegroup = model.graph.get_nodegroup_by_id(&ng);
        if nodegroup.is_some_and(|n| n.parentnodegroup_id.as_deref().is_some_and(|p| !p.is_empty())) {
            return Err(format!("{path}: '{}' is in a nested field group (it needs a parent entry); `remember` writes top-level field groups only", field.reference));
        }
        let lang = s.languages.first().map(String::as_str).unwrap_or("en");
        let refuse = |want: &str| format!("{path}: '{}' is a {} field and takes {want}; got {value}", field.reference, field.datatype);
        let (stored, shown): (Value, Value) = match field.datatype.as_str() {
            "string" => match value.as_str().map(str::trim).filter(|t| !t.is_empty()) {
                Some(text) => (json!({lang: {"value": text, "direction": "ltr"}}), json!(text)),
                None => return Err(refuse("a non-empty string")),
            },
            "number" => match value {
                Value::Number(_) => (value.clone(), value.clone()),
                _ => return Err(refuse("a number")),
            },
            "boolean" => match value {
                Value::Bool(_) => (value.clone(), value.clone()),
                _ => return Err(refuse("true or false")),
            },
            "date" | "edtf" => {
                let raw = match value {
                    Value::String(t) => t.trim().to_string(),
                    Value::Number(n) if field.datatype == "edtf" || n.is_u64() => format!("{:0>4}", n.to_string()),
                    _ => return Err(refuse("a date as a string")),
                };
                if ros_madair_handlers::date_bounds(&field.datatype, &raw).is_none() {
                    return Err(format!(
                        "{path}: '{raw}' cannot be read as a date for '{}' ({}). A date that cannot be read would match no date condition and sit outside every timeline, so it is not stored",
                        field.reference,
                        ros_madair_handlers::unreadable_dates_why(&field.datatype)
                    ));
                }
                (json!(raw), json!(raw))
            }
            "reference" => {
                let items: Vec<&Value> = match value {
                    Value::Array(a) => a.iter().collect(),
                    one => vec![one],
                };
                let (mut ids, mut labels) = (Vec::new(), Vec::new());
                for (n, item) in items.iter().enumerate() {
                    let slot = value_slot(item).ok_or_else(|| refuse("a term (its id, its label, or {\"guess\": …}), or a list of them"))?;
                    match resolver.concept(&[(m, f)], &slot, &format!("{path}[{n}]"))? {
                        Pick::Done(id) => {
                            labels.push(json!(s.vocab()?.label(&id).unwrap_or(&id)));
                            ids.push(json!(id));
                        }
                        Pick::Pending => {
                            // Not in the vocabulary at all: a refusal that names
                            // the nearest few terms, not a choice among every
                            // term (which invites picking a wrong one). A tie
                            // between terms that DO match stays a choice.
                            if resolver.log.pending.last().is_some_and(|r| r.status == crate::slots::SlotStatus::Unmatched) {
                                let report = resolver.log.pending.pop().expect("just checked");
                                let nearest: Vec<String> = report
                                    .candidates
                                    .iter()
                                    .take(NEAREST_NAMED)
                                    .map(|c| if c.label.is_empty() || c.label == c.id { c.id.clone() } else { format!("{} ({})", c.label, c.id) })
                                    .collect();
                                let terms = s.scope(&[(m, f)]).map(|sc| (0..sc.index.len()).filter(|&i| sc.in_scope(i)).count()).unwrap_or(0);
                                return Err(format!(
                                    "{path}: {item} is not a term of the vocabulary of '{}' ({terms} terms), and a term outside the vocabulary cannot be remembered. The nearest it has: {}. If one of those is what you mean, pass its id; if none is, say it in a text field or the note instead (`browse` with the model and this field lists every term). Nothing was written",
                                    field.reference,
                                    if nearest.is_empty() { "none".to_string() } else { nearest.join("; ") }
                                ));
                            }
                            pending = true
                        }
                    }
                }
                if ids.is_empty() && !pending {
                    return Err(refuse("at least one term"));
                }
                (Value::Array(ids), if labels.len() == 1 { labels.remove(0) } else { Value::Array(labels) })
            }
            "resource-instance" | "resource-instance-list" => {
                let items: Vec<&Value> = match value {
                    Value::Array(a) => a.iter().collect(),
                    one => vec![one],
                };
                if items.is_empty() || (field.datatype == "resource-instance" && items.len() > 1) {
                    return Err(refuse(if field.datatype == "resource-instance" { "one record (its id or exact name)" } else { "a record or a list of records (ids or exact names)" }));
                }
                let (mut links, mut named) = (Vec::new(), Vec::new());
                for item in items {
                    let Some(text) = item.as_str().map(str::trim).filter(|t| !t.is_empty()) else {
                        return Err(refuse("a record's id or exact name"));
                    };
                    // A record of this same call (a new one named earlier in it).
                    let target = match so_far.iter().find(|x| x.header.created && (x.resource_id == text || x.header.name.as_deref() == Some(text))) {
                        Some(new) => (new.resource_id.clone(), new.header.name.clone(), new.graph_id.clone()),
                        None => match crate::scene::subject_of(s, text)? {
                            Ok((tid, _)) => {
                                let e = s.entries(std::slice::from_ref(&tid))?;
                                let e = e.get(&tid).ok_or_else(|| format!("{path}: '{text}' is not a record these layers let you read"))?;
                                (tid, e.name.clone(), e.graph_id.clone())
                            }
                            // Absent, excluded or ambiguous: one wording for the
                            // first two, so a refusal is no oracle.
                            Err(why) if why["status"] == "candidates" => {
                                return Err(format!("{path}: '{text}' is not one record ({}): give the id. Nothing was written", why["candidates"]))
                            }
                            Err(_) => return Err(format!("{path}: '{text}' is not a record these layers let you read")),
                        },
                    };
                    if !field.target_models.is_empty() && !field.target_models.contains(&target.2) {
                        let want: Vec<String> = field.target_models.iter().map(|g| s.model_index(g).map(|i| s.models[i].name.clone()).unwrap_or_else(|| g.clone())).collect();
                        return Err(format!("{path}: '{}' links to {} records; '{text}' is not one", field.reference, want.join(" or ")));
                    }
                    named.push(json!({"id": target.0, "name": target.1}));
                    links.push(json!({"resourceId": target.0}));
                }
                (Value::Array(links), if named.len() == 1 { named.remove(0) } else { Value::Array(named) })
            }
            other => {
                return Err(format!(
                    "{path}: '{}' is a {other} field, which `remember` does not write (it writes string, number, boolean, date, edtf, reference and record-link fields)",
                    field.reference
                ))
            }
        };
        match groups.iter_mut().find(|g| g.0 == ng) {
            Some(g) => {
                g.1.insert(field.node_id.clone(), stored);
                g.2.insert(field.reference.clone(), shown);
            }
            None => {
                let (mut data, mut said) = (Map::new(), Map::new());
                data.insert(field.node_id.clone(), stored);
                said.insert(field.reference.clone(), shown);
                groups.push((ng, data, said));
            }
        }
    }
    if pending {
        return Ok(None);
    }
    // Tiles, and what a single-valued group does to what is already there.
    let existing = if is_new { Vec::new() } else { s.reader.resource_tiles(&id).map_err(|e| e.to_string())? };
    let mut forget: Vec<String> = Vec::new();
    if let Some(old) = &fact.replaces {
        match mem.facts.iter().find(|f| f.tile_id == *old) {
            Some(f) if f.resource_id == id => forget.push(old.clone()),
            Some(_) => return Err(format!("{at}: \"replaces\": tile {old} is a remembered fact about another record")),
            None => return Err(format!("{at}: \"replaces\": {old} is not a remembered fact. Only what was remembered here can be replaced: a base fact cannot be retracted")),
        }
    }
    let mut out = Vec::new();
    let mut tiles = Vec::new();
    for (ng, data, shown) in groups {
        let single = model.graph.get_nodegroup_by_id(&ng).is_none_or(|n| n.cardinality.as_deref() != Some("n"));
        let tile_id = mem.tile_id(&id, &ng, (!single).then_some(&data));
        // What `"replace": true` did here, said by field name in the answer:
        // an instruction is honoured or flagged, never dropped.
        let mut replace_said: Option<String> = None;
        if fact.replace && !single {
            // A list-valued group: the layer's OWN earlier entries of it on
            // this record are replaced; the base's cannot be retracted.
            let own: Vec<String> = mem
                .facts
                .iter()
                .filter(|f| f.resource_id == id && f.nodegroup_id == ng && f.tile_id != tile_id)
                .map(|f| f.tile_id.clone())
                .collect();
            let base = existing
                .iter()
                .filter(|t| t.nodegroup_id == ng && !mem.facts.iter().any(|f| t.tileid.as_deref() == Some(f.tile_id.as_str())))
                .count();
            let names: Vec<&str> = shown.keys().map(String::as_str).collect();
            let names = names.join(", ");
            replace_said = Some(match (own.len(), base) {
                (0, 0) => format!("nothing to replace: '{names}' holds a list and had no entry on this record; yours was added"),
                (0, b) => format!("NOT applied: '{names}' holds a list, and the {b} entr{} already there {} the base's, which cannot be retracted; yours was added beside {}", if b == 1 { "y" } else { "ies" }, if b == 1 { "is" } else { "are" }, if b == 1 { "it" } else { "them" }),
                (o, 0) => format!("'{names}' holds a list: your {o} earlier entr{} here {} replaced (see \"replaced\")", if o == 1 { "y" } else { "ies" }, if o == 1 { "was" } else { "were" }),
                (o, b) => format!("'{names}' holds a list: your {o} earlier entr{} here {} replaced (see \"replaced\"); the base's {b} cannot be retracted and still stand{} beside yours", if o == 1 { "y" } else { "ies" }, if o == 1 { "was" } else { "were" }, if b == 1 { "s" } else { "" }),
            });
            for t in own {
                if !forget.contains(&t) {
                    forget.push(t);
                }
            }
        }
        if single {
            let held = existing.iter().any(|t| t.nodegroup_id == ng) || so_far.iter().any(|f| f.resource_id == id && f.nodegroup_id == ng);
            if held && !fact.replace {
                let fields: Vec<&String> = shown.keys().collect();
                return Err(format!(
                    "{at}: {fields:?} is single-valued and this record already has a value. Pass \"replace\": true to have the remembered value stand in for it in your view (the base keeps its own; forgetting the fact brings it back)"
                ));
            }
            if fact.replace && !held {
                let names: Vec<&str> = shown.keys().map(String::as_str).collect();
                replace_said = Some(format!("nothing to replace: '{}' had no value on this record", names.join(", ")));
            }
        }
        // A single-valued group is one tile, and the remembered tile stands
        // in for the whole of it: the group's other fields are carried over
        // as they read now, so that correcting one does not blank the rest.
        let mut data = data;
        let mut carried: Vec<String> = Vec::new();
        if single {
            if let Some(old) = existing.iter().find(|t| t.nodegroup_id == ng) {
                for field in model.fields.iter().filter(|f| f.nodegroup.as_deref() == Some(ng.as_str()) && f.datatype != "semantic") {
                    if let (false, Some(v)) = (data.contains_key(&field.node_id), old.data.get(&field.node_id)) {
                        if !v.is_null() {
                            data.insert(field.node_id.clone(), v.clone());
                            carried.push(field.reference.clone());
                        }
                    }
                }
            }
        }
        let mut tile = json!({"tile": tile_id, "fields": shown});
        if !carried.is_empty() {
            tile["carried_over"] = json!(carried);
        }
        if let Some(said) = replace_said {
            tile["replace"] = json!(said);
        }
        tiles.push(tile);
        out.push(Fact {
            tile_id,
            resource_id: id.clone(),
            graph_id: model.graph_id.clone(),
            nodegroup_id: ng,
            data,
            shown,
            header: header.clone(),
            note: fact.note.as_ref().map(|n| n.trim().to_string()).filter(|n| !n.is_empty()),
            at: now(),
        });
    }
    let mut said = Map::new();
    said.insert("id".into(), json!(id));
    if let Some(n) = &header.name {
        said.insert("name".into(), json!(n));
    }
    said.insert("model".into(), json!(model.name));
    if is_new {
        said.insert("new_record".into(), json!(true));
    }
    said.insert("tiles".into(), Value::Array(tiles));
    if !forget.is_empty() {
        said.insert("replaced".into(), json!(forget));
    }
    Ok(Some((out, forget, Value::Object(said))))
}

/// The `remember` tool.
pub fn remember(s: &mut Session, req: &RememberRequest) -> Result<Value, String> {
    if s.memory.is_none() {
        return Err("this server has no memory directory (--memory): it is read-only".into());
    }
    if req.list {
        return list(s, req);
    }
    if req.limit.is_some() || req.offset.is_some() {
        return Err("remember: \"limit\" and \"offset\" page a \"list\": true; they mean nothing when writing".into());
    }
    if req.facts.is_empty() && req.forget.is_empty() {
        return Err("remember: give \"facts\" to remember, \"forget\" (tile ids of remembered facts), or \"list\": true to see what is remembered".into());
    }
    if req.facts.len() > MAX_FACTS {
        return Err(format!("remember: at most {MAX_FACTS} facts per call"));
    }
    let started = Instant::now();
    // Validate everything before anything is written.
    let (plan, log) = {
        let s: &Session = s;
        let mem = s.memory.as_ref().unwrap();
        let mut resolver = Resolver::new(s);
        let mut plan = Plan { facts: Vec::new(), forget: Vec::new(), said: Vec::new() };
        for id in &req.forget {
            if !mem.facts.iter().any(|f| f.tile_id == *id) {
                return Err(format!(
                    "forget: {id} is not a remembered fact. Only what was remembered here can be forgotten; a fact of the base cannot be retracted (remember a correcting note instead). Nothing was written"
                ));
            }
            plan.forget.push(id.clone());
        }
        let mut pending = false;
        for (i, fact) in req.facts.iter().enumerate() {
            match plan_fact(s, mem, i, fact, &mut resolver, &plan.facts)? {
                Some((facts, forget, said)) => {
                    plan.facts.extend(facts);
                    plan.forget.extend(forget);
                    plan.said.push(said);
                }
                None => pending = true,
            }
        }
        if pending || !resolver.log.pending.is_empty() {
            let mut out = crate::tools::choices(s, &resolver.log);
            out["next"] = json!("NOTHING WAS WRITTEN. For each slot pick a candidate and call again with its id in place of the guess.");
            return Ok(out);
        }
        (plan, resolver.log)
    };
    let mut out = Map::new();
    if !plan.said.is_empty() {
        out.insert("remembered".into(), Value::Array(plan.said));
    }
    if !plan.forget.is_empty() {
        out.insert("forgotten".into(), json!(plan.forget));
    }
    if !log.resolved.is_empty() {
        out.insert("resolved_as".into(), Value::Array(log.resolved_json()));
    }
    if req.dry_run {
        out.insert("dry_run".into(), json!("nothing was written"));
        out.insert("source".into(), s.source(false));
        return Ok(Value::Object(out));
    }
    let validate_ms = started.elapsed().as_secs_f64() * 1e3;
    let (cost, reload_ms) = s.write_memory(plan.facts, &plan.forget)?;
    let mem = s.memory.as_ref().unwrap();
    let round = |x: f64| (x * 10.0).round() / 10.0;
    let mut m = json!({
        "facts": mem.facts.len(),
        "ms": {"validate": round(validate_ms), "emit": round(cost.emit_ms), "reload": round(reload_ms)},
    });
    if mem.signed() {
        m["ms"]["sign"] = json!(round(cost.sign_ms));
    } else {
        m["unsigned"] = json!("the memory layer is not signed (no --memory-key): it opens only under a policy that accepts unsigned layers");
    }
    out.insert("memory".into(), m);
    out.insert(
        "note".into(),
        json!("remembered facts are yours, not the base's: reads mark them \"remembered\". `forget` takes the tile ids above; a fact of the base cannot be retracted."),
    );
    out.insert("source".into(), s.source(false));
    Ok(Value::Object(out))
}

impl Session {
    /// Attach a memory directory: replay its journal, bring its overlay up to
    /// date (re-stating the names of the base records it touches from the
    /// base as it is NOW), and reopen the reader with the overlay on top.
    pub fn attach_memory(&mut self, dir: &Path, key: Option<&Path>) -> Result<(), String> {
        let mut mem = Memory::open(dir, key)?;
        // The reader is the base alone at this point: refresh what the
        // overlay restates of it.
        let touched: Vec<String> = mem.facts.iter().filter(|f| !f.header.created).map(|f| f.resource_id.clone()).collect();
        let now = self.entries(&touched)?;
        let mut orphaned: HashSet<String> = HashSet::new();
        for f in mem.facts.iter_mut().filter(|f| !f.header.created) {
            match now.get(&f.resource_id) {
                Some(e) => f.header = Header { name: e.name.clone(), description: e.description.clone(), created: false },
                None => {
                    orphaned.insert(f.resource_id.clone());
                }
            }
        }
        if !orphaned.is_empty() {
            eprintln!(
                "ros-madair-mcp: memory: {} record(s) with remembered facts are no longer in the base (or no longer readable); the facts are kept under the names last seen",
                orphaned.len()
            );
        }
        let stale = mem.stale();
        self.memory = Some(mem);
        if stale {
            // Also the repair after a crash between journal and switch.
            self.write_memory(Vec::new(), &[])?;
            return Ok(());
        }
        let layer = self.memory.as_ref().and_then(|m| m.layer());
        let reader = self.open_with(layer.as_deref())?;
        self.install(reader, layer.as_deref());
        Ok(())
    }

    /// Re-emit the overlay with `add` and without `forget`, check that the
    /// stack OPENS with it under the server's policy, and only then journal
    /// the change and read through it. If the stack would not open (an
    /// unsigned overlay under a strict policy, a key that is not among the
    /// pinned signers) nothing is written and the session is as it was.
    /// Returns the cost and the milliseconds the reopen took.
    pub(crate) fn write_memory(&mut self, add: Vec<Fact>, forget: &[String]) -> Result<(WriteCost, f64), String> {
        let graphs: HashMap<String, Value> = self
            .models
            .iter()
            .enumerate()
            .filter(|(m, _)| self.denied_model(*m).is_none())
            .map(|(_, m)| (m.graph_id.clone(), serde_json::to_value(&m.graph).unwrap_or(Value::Null)))
            .collect();
        let base_uri = self.base_uri().unwrap_or_else(|| BASE_URI.to_string());
        let mem = self.memory.as_ref().ok_or("no memory directory")?;
        let facts = mem.after(&add, forget);
        let (staged, cost) = mem.stage(&facts, &graphs, &self.languages, &base_uri)?;
        let started = Instant::now();
        let reader = match self.open_with(staged.as_deref()) {
            Ok(r) => r,
            Err(e) => {
                mem.discard(staged.as_deref());
                return Err(format!("{e}. NOTHING WAS WRITTEN"));
            }
        };
        self.memory.as_mut().unwrap().commit(facts, &add, forget, staged.as_deref())?;
        self.install(reader, staged.as_deref());
        Ok((cost, started.elapsed().as_secs_f64() * 1e3))
    }
}
