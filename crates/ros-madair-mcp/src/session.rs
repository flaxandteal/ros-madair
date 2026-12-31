// SPDX-License-Identifier: AGPL-3.0-or-later
//! One server session: the opened reader, the models, and what is derived from
//! them once and kept for the session's life (the vocabulary, each concept
//! field's scope, the label map hydration uses).

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use alizarin_core::extension_type_registry::ExtensionTypeRegistry;
use alizarin_core::graph::{StaticGraph, StaticNode};
use ros_madair_duck::{
    DuckReader, HeadTrust, LabelSource, ManifestStatus, OntologyExpansion, SummaryAnswer,
    TrustPolicy,
};
use ros_madair_handlers::{default_registry, ontology};
use ros_madair_query::{
    FacetKey, FacetSpec, FieldRef, Measure, ModelCatalog, NodePredicate, Query,
};
use ros_madair_resolve::{Index, IndexOptions, Item, LabelKind, Params};
use serde_json::{json, Value};

/// How the server was asked to open.
pub struct Config {
    /// Layer directories, base first.
    pub layers: Vec<PathBuf>,
    /// Directories (or files) of model graphs.
    pub graphs: Vec<PathBuf>,
    pub policy: TrustPolicy,
    /// Preferred display languages, best first.
    pub languages: Vec<String>,
    /// Sub-class / sub-property / inverse lists: those of `--expansion`, and,
    /// where `--ontology` was given, the ontology's own hierarchy. Empty =
    /// exact matching only.
    pub expansion: OntologyExpansion,
}

/// One queryable field of a model.
#[derive(Debug, Clone)]
pub struct Field {
    /// Dotted alias path from the model root.
    pub path: String,
    pub alias: String,
    /// What a query names it by: the bare alias (the IR's usual form).
    pub reference: String,
    pub name: String,
    pub node_id: String,
    pub nodegroup: Option<String>,
    pub datatype: String,
    pub predicate: NodePredicate,
    /// Whether a text condition can name it: a string field that some layer's
    /// text index covers.
    pub text: bool,
    /// The field's own node class(es) (its range).
    pub classes: Vec<String>,
    /// Its parent node's class(es) (its domain).
    pub domain_classes: Vec<String>,
    /// Every ontology property recorded for it (node, schema edge, link config).
    pub properties: Vec<String>,
    /// Link fields: the models its config says it may point at.
    pub target_models: Vec<String>,
    /// Concept fields: the collection its config names, if any.
    pub collection: Option<String>,
    pub description: Option<String>,
}

pub struct Model {
    pub graph: StaticGraph,
    pub graph_id: String,
    pub name: String,
    pub slug: String,
    pub classes: Vec<String>,
    pub fields: Vec<Field>,
    /// Records of this model, from the layers' summaries (an upper bound under
    /// overlays). `None` when no summary says.
    pub records: Option<u64>,
}

impl Model {
    /// Describe one model graph (`records` from the layers' summaries, if known).
    ///
    /// `languages`: the session's, best first. The name is the graph's in the
    /// first of them it is written in (then English, then its lowest tag); the
    /// slug is always made from the English-first name, as the emitter makes the
    /// manifest's, so it does not change with `--lang`.
    pub fn from_graph(
        graph: StaticGraph,
        registry: &ExtensionTypeRegistry,
        records: Option<u64>,
        languages: &[String],
    ) -> Model {
        let langs: Vec<&str> = languages.iter().map(String::as_str).collect();
        let name = ros_madair_query::graph_name_in(&graph, &langs);
        Model {
            graph_id: graph.graph_id().to_string(),
            slug: slugify(&ros_madair_query::graph_name_in(&graph, &[])),
            classes: ontology::model_classes(&graph),
            fields: fields_of(&graph, registry),
            records,
            name,
            graph,
        }
    }

    pub fn field(&self, reference: &str) -> Option<&Field> {
        self.fields
            .iter()
            .find(|f| f.alias == reference || f.path == reference)
    }
}

/// What the vocabulary says about one concept.
#[derive(Debug, Clone, Default)]
pub struct ConceptInfo {
    pub labels: Vec<(LabelKind, String)>,
    pub note: Option<String>,
    pub collections: Vec<String>,
    pub parents: Vec<String>,
}

/// The head's vocabulary, loaded once.
pub struct Vocab {
    pub source: LabelSource,
    pub concepts: HashMap<String, ConceptInfo>,
    /// Collection id → (label, number of concepts), when the head says.
    pub collections: BTreeMap<String, (String, usize)>,
    pub has_collections: bool,
    pub has_notes: bool,
    /// Every concept (and each collection, as context only).
    pub index: Index,
}

pub fn collection_item_id(id: &str) -> String {
    format!("collection:{id}")
}

impl Vocab {
    /// A concept's display label: its first preferred label (in the session's
    /// language order), else its first alternative one. Never a hidden label:
    /// those are for matching a guess, and a concept with nothing else has no
    /// display label (callers then show its id).
    pub fn label(&self, id: &str) -> Option<&str> {
        self.concepts
            .get(id)
            .and_then(|c| c.labels.iter().find(|(k, _)| *k != LabelKind::Hidden))
            .map(|l| l.1.as_str())
    }

    /// The matcher item for one concept; one with no label is named by its id.
    fn item(&self, id: &str, selectable: bool) -> Item {
        let mut item = Item::new(id);
        match self.concepts.get(id) {
            Some(info) => {
                for (kind, text) in &info.labels {
                    item = item.label(*kind, text.clone());
                }
                if info.labels.is_empty() {
                    item = item.label(LabelKind::Identifier, id);
                }
                for p in &info.parents {
                    item = item.parent(p.clone());
                }
                if let Some(note) = &info.note {
                    item = item.note(note.clone());
                }
            }
            None => item = item.label(LabelKind::Identifier, id),
        }
        if !selectable {
            item = item.context_only();
        }
        item
    }

    fn collection_item(&self, id: &str) -> Item {
        let label = self.collections.get(id).map(|c| c.0.as_str()).unwrap_or(id);
        Item::new(collection_item_id(id))
            .label(LabelKind::Preferred, label)
            .context_only()
    }
}

/// The vocabulary a concept field draws from: declared ∪ observed.
pub struct Scope {
    /// The in-scope concepts, the ancestors and collections that give them
    /// context, and nothing else.
    pub index: Index,
    /// Per item: records of the field's model(s) carrying the concept or one
    /// beneath it (the roll-up count), 0 when it does not occur.
    pub records: Vec<u64>,
    pub declared: Vec<bool>,
    pub observed: Vec<bool>,
    /// The collection the model declares for the field, if it does.
    pub declared_collection: Option<String>,
    /// Whether the head could list that collection's members.
    pub declared_usable: bool,
    pub observed_count: usize,
    pub declared_count: usize,
    /// Whether counts are rolled up through the hierarchy.
    pub rollup: bool,
}

impl Scope {
    pub fn in_scope(&self, i: usize) -> bool {
        self.declared[i] || self.observed[i]
    }
    pub fn origin(&self, i: usize) -> &'static str {
        match (self.declared[i], self.observed[i]) {
            (true, true) => "declared+observed",
            (true, false) => "declared",
            (false, true) => "observed",
            (false, false) => "none",
        }
    }
}

/// One record's entry row, as [`Session::entries`] gives it.
#[derive(Debug, Clone)]
pub struct Entry {
    pub graph_id: String,
    /// Index into the session's models; `None` when the server was not given
    /// the record's model graph.
    pub model: Option<usize>,
    pub name: Option<String>,
    pub description: Option<String>,
}

pub struct Session {
    pub reader: DuckReader,
    pub registry: ExtensionTypeRegistry,
    pub models: Vec<Model>,
    pub languages: Vec<String>,
    pub expansion: OntologyExpansion,
    pub params: Params,
    /// The semantic channel of resolution (an embedding model plus the layers'
    /// term vectors). Absent unless [`enable_vectors`](Self::enable_vectors)
    /// found both; see [`crate::semantic`].
    pub semantic: crate::semantic::SemanticState,
    layer_names: Vec<String>,
    vocab: OnceCell<Vocab>,
    scopes: RefCell<HashMap<String, Rc<Scope>>>,
    labels: OnceCell<HashMap<String, String>>,
    excluded: OnceCell<HashSet<String>>,
    /// The layers the server was opened on (a memory overlay is stacked on
    /// these) and the policy they were judged by, for [`reload`](Self::reload).
    base_layers: Vec<PathBuf>,
    policy: TrustPolicy,
    /// The memory directory, when the server was started with one
    /// ([`attach_memory`](Self::attach_memory)). `None` = read-only.
    pub memory: Option<crate::memory::Memory>,
    /// The branch library, when the server was started with one
    /// ([`attach_branches`](Self::attach_branches)): what `graft` offers and
    /// what the memory journal's grafts are replayed against.
    pub branches: Option<crate::branch::Library>,
    /// The ontology the server was given, with the base's own models checked
    /// against it ([`attach_ontology`](Self::attach_ontology)): what `graft`
    /// and `extend` are decided by. Present with or without a library.
    pub ontology: Option<crate::branch::Checked>,
    /// The grafts and extensions the other layers' journals name ([`Self::layer_schema`]).
    pub(crate) layer_schema: OnceCell<Vec<crate::branch::LayerChange>>,
    /// The stack's layers by label, and what the remembered ones hold
    /// ([`crate::stack`]). Rebuilt whenever the reader is replaced.
    pub stack: crate::stack::Stack,
    /// Whether the memory overlay is on the stack being read (it is not while
    /// nothing is remembered).
    pub(crate) overlay_on: bool,
    /// `--memory-fields`: with a memory directory, `overview` lists every
    /// readable model's fields ([`crate::memory::field_list`]). On unless
    /// turned off.
    pub memory_fields: bool,
    /// `--memory-text-cap` (EXPERIMENTAL): the longest free text `remember`
    /// takes, in characters; `None` (the default) = no cap. See
    /// [`crate::memory::TextCap`].
    pub memory_text_cap: Option<usize>,
    /// `--memory-name-cap` (EXPERIMENTAL): the limit for a record's name while
    /// the text cap is on ([`crate::memory::NAME_CAP`] unless set).
    pub memory_name_cap: usize,
    /// What the wire has sent in full ([`crate::protocol::Wire`]).
    pub wire: crate::protocol::Wire,
    /// `--base-form-hint` ([`crate::lang`]); `Auto` unless the caller sets it.
    pub hint_mode: crate::lang::HintMode,
    lang_profile: OnceCell<crate::lang::Profile>,
    concept_values: OnceCell<ConceptValues>,
}

/// The label VALUE ids of the vocabulary: what a `concept` / `concept-list`
/// tile stores in place of the concept's own id (see
/// `DuckReader::concept_value_ids`).
#[derive(Debug, Default)]
pub struct ConceptValues {
    /// concept id → `(language tag if known, value id)`, as the reader lists them.
    pub of_concept: HashMap<String, Vec<(Option<String>, String)>>,
    /// value id → concept id.
    pub concept_of: HashMap<String, String>,
}

/// String fields whose tiles the language sample looks at, at most, and the
/// tiles read of each: see [`Session::lang_profile`].
const LANG_SAMPLE_FIELDS: usize = 24;
const LANG_SAMPLE_TILES: usize = 8;

/// Count the language tags of the localised strings in a tile value
/// (`{"ga": {"value": "…"}}`, or a list of them).
fn count_string_tags(v: &Value, out: &mut BTreeMap<String, u64>) {
    match v {
        Value::Array(a) => a.iter().for_each(|x| count_string_tags(x, out)),
        Value::Object(o) => {
            for (tag, x) in o {
                if x.get("value")
                    .and_then(Value::as_str)
                    .is_some_and(|t| !t.trim().is_empty())
                {
                    *out.entry(tag.clone()).or_default() += 1;
                }
            }
        }
        _ => {}
    }
}

/// Records per model. One layer: what its summary says (exact, and free). A
/// stack: the composed entry table, so a record held by several layers (a tier
/// stacked on its full head, a memory layer adding to a base record) counts
/// ONCE; the summaries would add it up once per layer.
fn model_counts(reader: &DuckReader) -> HashMap<String, u64> {
    if reader.layer_count() > 1 {
        if let Ok(Some(counts)) = reader.composed_model_counts() {
            return counts;
        }
    }
    match reader.models(None) {
        SummaryAnswer::Known(list) | SummaryAnswer::Unknown { partial: list } => list
            .into_iter()
            .map(|m| (m.graph_id.clone(), m.resource_count()))
            .collect(),
    }
}

fn slugify(name: &str) -> String {
    let mut s: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    while s.contains("--") {
        s = s.replace("--", "-");
    }
    s.trim_matches('-').to_string()
}

/// Read every model graph under `paths` (a directory of `*.json`, or a file).
/// A file is `{"graph": [ … ]}` (the Arches export) or a bare graph object.
pub fn load_graphs(paths: &[PathBuf]) -> Result<Vec<StaticGraph>, String> {
    let mut files: Vec<PathBuf> = Vec::new();
    for p in paths {
        if p.is_dir() {
            let mut dir = p.clone();
            if dir.join("graphs").is_dir() {
                dir = dir.join("graphs");
            }
            if dir.join("resource_models").is_dir() {
                dir = dir.join("resource_models");
            }
            let mut found: Vec<PathBuf> = std::fs::read_dir(&dir)
                .map_err(|e| format!("reading {}: {e}", dir.display()))?
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|f| {
                    f.extension().is_some_and(|x| x == "json")
                        && !f
                            .file_stem()
                            .is_some_and(|s| s.to_string_lossy().starts_with('_'))
                })
                .collect();
            found.sort();
            files.extend(found);
        } else {
            files.push(p.clone());
        }
    }
    let mut graphs: Vec<StaticGraph> = Vec::new();
    for f in files {
        let text =
            std::fs::read_to_string(&f).map_err(|e| format!("reading {}: {e}", f.display()))?;
        let raw: Value =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", f.display()))?;
        let docs: Vec<Value> = match raw.get("graph").and_then(Value::as_array) {
            Some(list) => list.clone(),
            None => vec![raw],
        };
        for doc in docs {
            let mut graph: StaticGraph = serde_json::from_value(doc)
                .map_err(|e| format!("{}: not a model graph: {e}", f.display()))?;
            graph.build_indices();
            if !graphs.iter().any(|g| g.graph_id() == graph.graph_id()) {
                graphs.push(graph);
            }
        }
    }
    Ok(graphs)
}

fn collection_of(node: &StaticNode) -> Option<String> {
    ["rdmCollection", "controlledList"]
        .iter()
        .find_map(|k| node.config.get(*k).and_then(Value::as_str))
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn fields_of(graph: &StaticGraph, registry: &ExtensionTypeRegistry) -> Vec<Field> {
    let catalog = ModelCatalog::build(graph, Some(registry));
    let mut alias_count: HashMap<&str, usize> = HashMap::new();
    for p in &catalog.paths {
        *alias_count.entry(p.alias.as_str()).or_default() += 1;
    }
    catalog
        .paths
        .iter()
        .filter_map(|p| {
            let node = graph.find_node_by_alias(&p.alias)?;
            let mut properties = ontology::link_properties(graph, node);
            if let Some(prop) = &p.property {
                if !properties.contains(prop) {
                    properties.insert(0, prop.clone());
                }
            }
            Some(Field {
                path: p.path.clone(),
                alias: p.alias.clone(),
                reference: if alias_count[p.alias.as_str()] == 1 {
                    p.alias.clone()
                } else {
                    p.path.clone()
                },
                name: node.name.clone(),
                node_id: node.nodeid.clone(),
                nodegroup: node.nodegroup_id.clone(),
                datatype: p.datatype.clone(),
                predicate: p.predicate,
                text: ros_madair_handlers::text::is_text_datatype(&p.datatype),
                classes: p.classes.clone(),
                domain_classes: ontology::link_domain_classes(graph, node),
                properties,
                target_models: p.target_models.clone(),
                collection: collection_of(node),
                description: node
                    .description
                    .as_ref()
                    .map(|d| d.to_string_default())
                    .filter(|d| !d.trim().is_empty()),
            })
        })
        .collect()
}

impl Session {
    /// The config of the node `node_id`, in whichever model holds it.
    pub(crate) fn node_config(&self, node_id: &str) -> Option<Value> {
        let node = self
            .models
            .iter()
            .find_map(|m| m.graph.get_node_by_id(node_id))?;
        (!node.config.is_empty()).then(|| {
            Value::Object(
                node.config
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            )
        })
    }

    /// A `duration` or `relative-time` value as its handler displays it.
    pub(crate) fn time_text(&self, field: &Field, stored: &Value) -> Option<String> {
        let lang = self.languages.first().map(String::as_str).unwrap_or("en");
        let config = self.node_config(&field.node_id);
        let text = self
            .registry
            .render_display_with_config(&field.datatype, stored, lang, config.as_ref())
            .ok()
            .flatten()?;
        let epoch = stored
            .get("epoch")
            .and_then(Value::as_str)
            .or_else(|| config.as_ref()?.get("epochDefault")?.as_str());
        Some(match epoch.filter(|_| field.datatype == "relative-time") {
            Some(epoch) => format!("{text} from {epoch}"),
            None => text,
        })
    }

    /// A time field's scale and epoch, for a message: `, in days from arrival`.
    pub(crate) fn time_scale_said(&self, field: &Field) -> String {
        let Some(config) = self.node_config(&field.node_id) else {
            return String::new();
        };
        let mut out = String::new();
        if let Some(unit) = config.get("unit").and_then(Value::as_str) {
            // Whole units, unless the node keeps decimal places of one.
            match config.get("precision").and_then(Value::as_i64).unwrap_or(0) {
                0 => out.push_str(&format!(", in whole {unit}s")),
                p => out.push_str(&format!(", in {unit}s, precision {p}")),
            }
        }
        if let Some(epoch) = config.get("epochDefault").and_then(Value::as_str) {
            out.push_str(&format!(" from {epoch}"));
        }
        out
    }

    pub fn open(config: &Config) -> Result<Session, String> {
        if config.layers.is_empty() {
            return Err("no layer directory given".into());
        }
        let dirs: Vec<&Path> = config.layers.iter().map(PathBuf::as_path).collect();
        let reader = DuckReader::open_layers_with_policy(&dirs, &config.policy)
            .map_err(|e| e.to_string())?;
        let registry = default_registry();
        let graphs = load_graphs(&config.graphs)?;
        if graphs.is_empty() {
            return Err("no model graph found (give --graphs <dir>)".into());
        }
        let counts = model_counts(&reader);
        let languages: Vec<String> = if config.languages.is_empty() {
            vec!["en".into()]
        } else {
            config.languages.clone()
        };
        let mut models: Vec<Model> = graphs
            .into_iter()
            .map(|graph| {
                let records = counts.get(graph.graph_id()).copied();
                Model::from_graph(graph, &registry, records, &languages)
            })
            .collect();
        // A string field takes a text filter only if some layer's text index
        // covers it: a condition restricted to one that none does is refused.
        for model in &mut models {
            for field in &mut model.fields {
                field.text =
                    field.text && reader.text_indexes_field(&model.graph_id, &field.node_id);
            }
        }
        let mut session = Session {
            reader,
            registry,
            models,
            languages,
            expansion: config.expansion.clone(),
            params: Params::default(),
            semantic: crate::semantic::SemanticState::not_configured(),
            layer_names: config
                .layers
                .iter()
                .map(|p| p.display().to_string())
                .collect(),
            vocab: OnceCell::new(),
            scopes: RefCell::new(HashMap::new()),
            labels: OnceCell::new(),
            excluded: OnceCell::new(),
            base_layers: config.layers.clone(),
            policy: config.policy.clone(),
            memory: None,
            branches: None,
            ontology: None,
            layer_schema: OnceCell::new(),
            stack: Default::default(),
            overlay_on: false,
            memory_fields: true,
            memory_text_cap: None,
            memory_name_cap: crate::memory::NAME_CAP,
            wire: Default::default(),
            hint_mode: Default::default(),
            lang_profile: OnceCell::new(),
            concept_values: OnceCell::new(),
        };
        session.restack();
        Ok(session)
    }

    /// The languages the BASE layers' labels and strings are tagged with,
    /// worked out once. Labels: every row of the label store, grouped. Strings:
    /// a sample, the first few tiles of up to [`LANG_SAMPLE_FIELDS`] string
    /// fields taken in turn from each readable model (a field or model a tier
    /// excludes is not looked at). A read that fails counts as nothing found.
    pub fn lang_profile(&self) -> &crate::lang::Profile {
        self.lang_profile.get_or_init(|| {
            let mut profile = crate::lang::Profile {
                labels: self
                    .reader
                    .label_languages()
                    .unwrap_or_default()
                    .into_iter()
                    .collect(),
                ..Default::default()
            };
            // Round-robin over the models, so one model's fields do not use up the cap.
            let per_model: Vec<Vec<&Field>> = self
                .models
                .iter()
                .enumerate()
                .filter(|(m, _)| self.denied_model(*m).is_none())
                .map(|(_, model)| {
                    let mut seen = HashSet::new();
                    model
                        .fields
                        .iter()
                        .filter(|f| {
                            ros_madair_handlers::text::is_text_datatype(&f.datatype)
                                && self.denied(f).is_none()
                        })
                        .filter(|f| {
                            f.nodegroup
                                .as_ref()
                                .is_some_and(|ng| seen.insert(ng.clone()))
                        })
                        .collect()
                })
                .collect();
            let deepest = per_model.iter().map(Vec::len).max().unwrap_or(0);
            for depth in 0..deepest {
                for field in per_model.iter().filter_map(|fields| fields.get(depth)) {
                    if profile.fields_sampled >= LANG_SAMPLE_FIELDS {
                        profile.fields_skipped += 1;
                        continue;
                    }
                    profile.fields_sampled += 1;
                    let ng = field.nodegroup.as_deref().unwrap_or_default();
                    for data in self
                        .reader
                        .tile_data_sample(ng, LANG_SAMPLE_TILES)
                        .unwrap_or_default()
                    {
                        if let Ok(Value::Object(o)) = serde_json::from_str::<Value>(&data) {
                            if let Some(v) = o.get(&field.node_id) {
                                count_string_tags(v, &mut profile.strings);
                            }
                        }
                    }
                }
            }
            profile
        })
    }

    /// The languages the base-form hint is given for; `None` = no hint. Under
    /// `Auto` this is [`crate::lang::hint_languages`] of the head's profile;
    /// `On` gives the hint whatever the head says (naming the languages found,
    /// if any), `Off` never.
    pub fn base_form_hint(&self) -> Option<Vec<String>> {
        match self.hint_mode {
            crate::lang::HintMode::Off => None,
            crate::lang::HintMode::On => Some(crate::lang::hint_languages(self.lang_profile())),
            crate::lang::HintMode::Auto => {
                Some(crate::lang::hint_languages(self.lang_profile())).filter(|l| !l.is_empty())
            }
        }
    }

    /// Whether names here are taken to be Irish: the head's labels or strings
    /// are tagged `ga`. A record's display name carries no tag of its own.
    pub fn irish(&self) -> bool {
        self.lang_profile().has("ga")
    }

    /// Open the base layers, with `overlay` (a memory generation) on top when
    /// given, under the SAME policy the server was started with.
    pub(crate) fn open_with(&self, overlay: Option<&Path>) -> Result<DuckReader, String> {
        let mut refs: Vec<&Path> = self.base_layers.iter().map(PathBuf::as_path).collect();
        refs.extend(overlay);
        DuckReader::open_layers_with_policy(&refs, &self.policy).map_err(|e| match overlay {
            Some(_) => format!(
                "the stack does not open with the memory layer on it: {e} (an unsigned memory layer needs a policy that accepts unsigned layers; a signed one needs its key among the accepted signers)"
            ),
            None => e.to_string(),
        })
    }

    /// Read through `reader` from now on, and drop what was derived from the
    /// old reader's records (model counts, which fields take a text filter,
    /// the per-field vocabulary scopes). The vocabulary and the label map are
    /// the base's and are kept.
    pub(crate) fn install(&mut self, reader: DuckReader, overlay: Option<&Path>) {
        let counts = model_counts(&reader);
        for model in &mut self.models {
            model.records = counts.get(&model.graph_id).copied();
            for field in &mut model.fields {
                field.text = ros_madair_handlers::text::is_text_datatype(&field.datatype)
                    && reader.text_indexes_field(&model.graph_id, &field.node_id);
            }
        }
        self.reader = reader;
        self.layer_names = self
            .base_layers
            .iter()
            .chain(overlay.map(Path::to_path_buf).iter())
            .map(|p| p.display().to_string())
            .collect();
        self.scopes.borrow_mut().clear();
        self.overlay_on = overlay.is_some();
        self.restack();
    }

    /// The policy the server was started with (every stack this session
    /// opens is opened under it).
    pub(crate) fn policy(&self) -> &TrustPolicy {
        &self.policy
    }

    /// The layer directories the server was opened on, base first (the
    /// server's own memory overlay is not among them).
    pub(crate) fn base_layer_dirs(&self) -> &[PathBuf] {
        &self.base_layers
    }

    /// The base URI the first base layer's manifest states, if it has one.
    pub fn base_uri(&self) -> Option<String> {
        let bytes = self.reader.layer_trust().first()?.manifest_bytes()?;
        serde_json::from_slice::<Value>(bytes).ok()?["base_uri"]
            .as_str()
            .map(String::from)
    }

    /// Turn the semantic channel on with `embedder`, if a layer carries term
    /// vectors in its space. Returns whether it is now active; when it is not,
    /// `semantic.status_json()` says why and resolution stays lexical.
    pub fn enable_vectors(
        &mut self,
        embedder: Box<dyn ros_madair_format::term_vectors::Embedder>,
    ) -> Result<bool, String> {
        self.semantic = crate::semantic::SemanticState::enable(&self.reader, embedder)?;
        Ok(self.semantic.is_active())
    }

    /// Whether any model or field carries an ontology class or property. When
    /// none does, `class` / `domain_class` / `property` in a guess have nothing
    /// to match and the server does not suggest them.
    pub fn has_ontology(&self) -> bool {
        self.models.iter().any(|m| {
            !m.classes.is_empty()
                || m.fields.iter().any(|f| {
                    !f.classes.is_empty()
                        || !f.domain_classes.is_empty()
                        || !f.properties.is_empty()
                })
        })
    }

    pub fn model_index(&self, graph_id: &str) -> Option<usize> {
        self.models.iter().position(|m| m.graph_id == graph_id)
    }

    /// `(graph, every other model)` for a compile whose scope is model `m`.
    pub fn graphs_around(&self, m: usize) -> (&StaticGraph, Vec<&StaticGraph>) {
        (
            &self.models[m].graph,
            self.models
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != m)
                .map(|(_, x)| &x.graph)
                .collect(),
        )
    }

    /// The refusal for model `m` when a layer's tier excludes it, in the
    /// reader's words.
    pub fn denied_model(&self, m: usize) -> Option<String> {
        let id = &self.models[m].graph_id;
        self.excluded()
            .contains(id)
            .then(|| format!("denied: model '{id}' is out of scope for this tier (excluded model)"))
    }

    /// The models some layer's tier excludes (`DuckReader::excluded_models`),
    /// read once: the stack does not change while the session is open.
    pub fn excluded(&self) -> &HashSet<String> {
        self.excluded.get_or_init(|| self.reader.excluded_models())
    }

    /// A resolved model slot, or the refusal when a model it names is excluded.
    pub fn refuse_excluded(
        &self,
        pick: crate::slots::Pick<crate::fields::ModelPick>,
    ) -> Result<crate::slots::Pick<crate::fields::ModelPick>, String> {
        if let crate::slots::Pick::Done(p) = &pick {
            if let Some(refusal) = p.models.iter().find_map(|m| self.denied_model(*m)) {
                return Err(refusal);
            }
        }
        Ok(pick)
    }

    /// What each of `ids` is: its model, display name and description, from the
    /// entry table. A record of a model some layer's tier excludes is LEFT OUT
    /// (the reader's by-id lookups return what the layers hold, and a full
    /// layer under a tiered one still holds it), and so is an id no layer has.
    /// This is the only way a tool may name a record it was not asked for.
    pub fn entries(&self, ids: &[String]) -> Result<HashMap<String, Entry>, String> {
        let mut out = HashMap::new();
        let excluded = self.excluded();
        let mut wanted: Vec<String> = ids.to_vec();
        wanted.sort();
        wanted.dedup();
        for chunk in wanted.chunks(500) {
            for (id, (graph_id, _, name, description)) in self
                .reader
                .resource_entries(chunk)
                .map_err(|e| e.to_string())?
            {
                if excluded.contains(&graph_id) {
                    continue;
                }
                out.insert(
                    id,
                    Entry {
                        model: self.model_index(&graph_id),
                        graph_id,
                        name: name.filter(|n| !n.trim().is_empty()),
                        description: description.filter(|d| !d.trim().is_empty()),
                    },
                );
            }
        }
        Ok(out)
    }

    /// Drop from `names` (record id → display name) every record of a model
    /// some layer's tier excludes. A name gathered from a tile's title cache or
    /// from `DuckReader::descriptors` is whatever the layers hold; a full
    /// layer under a tiered one holds the names the tier leaves out. Nothing
    /// is read when no model is excluded.
    pub fn withhold_excluded_names(
        &self,
        names: &mut HashMap<String, String>,
    ) -> Result<(), String> {
        let excluded = self.excluded();
        if excluded.is_empty() || names.is_empty() {
            return Ok(());
        }
        let ids: Vec<String> = names.keys().cloned().collect();
        for chunk in ids.chunks(500) {
            for (id, (graph_id, ..)) in self
                .reader
                .resource_entries(chunk)
                .map_err(|e| e.to_string())?
            {
                if excluded.contains(&graph_id) {
                    names.remove(&id);
                }
            }
        }
        Ok(())
    }

    /// The nodegroups more than one layer writes for the same resource
    /// (`DuckReader::multi_writer_nodegroups`), named by model and field group
    /// where a graph says. `None` when there is none (or one layer).
    pub fn multi_writer_report(&self) -> Result<Option<Value>, String> {
        let found = self
            .reader
            .multi_writer_nodegroups()
            .map_err(|e| e.to_string())?;
        if found.is_empty() {
            return Ok(None);
        }
        // Per model: how many field groups, and the most records any one of
        // them is doubly held for. The per-group ids are of no use to a caller.
        let mut by_model: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        let mut layers: Vec<usize> = Vec::new();
        for w in &found {
            let owner = self
                .models
                .iter()
                .find(|m| {
                    m.fields
                        .iter()
                        .any(|f| f.nodegroup.as_deref() == Some(w.nodegroup_id.as_str()))
                })
                .map(|m| m.name.clone())
                .unwrap_or_else(|| "(a model the server has no graph for)".to_string());
            let e = by_model.entry(owner).or_default();
            e.0 += 1;
            e.1 = e.1.max(w.resources);
            for l in &w.layers {
                if !layers.contains(l) {
                    layers.push(*l);
                }
            }
        }
        layers.sort_unstable();
        let models: serde_json::Map<String, Value> = by_model
            .into_iter()
            .map(|(name, (groups, records))| {
                (name, json!({"field_groups": groups, "records": records}))
            })
            .collect();
        Ok(Some(
            json!({"field_groups": found.len(), "layers": layers, "models": models}),
        ))
    }

    /// Whether a field's nodegroup was cut by the tier; the refusal, if so, in
    /// the compiler's own words.
    pub fn denied(&self, field: &Field) -> Option<String> {
        let ng = field.nodegroup.as_deref()?;
        self.reader.excluded_nodegroups().contains(ng).then(|| {
            format!(
                "denied: '{}' is out of scope for this tier (nodegroup '{ng}' was excluded at emit)",
                field.reference
            )
        })
    }

    /// The vocabulary's label value ids, read once (the vocabulary is the
    /// base's: a memory layer carries none).
    pub fn concept_values(&self) -> Result<&ConceptValues, String> {
        if self.concept_values.get().is_none() {
            let mut out = ConceptValues::default();
            for (concept, lang, value) in
                self.reader.concept_value_ids().map_err(|e| e.to_string())?
            {
                out.concept_of
                    .entry(value.clone())
                    .or_insert_with(|| concept.clone());
                out.of_concept
                    .entry(concept)
                    .or_default()
                    .push((lang, value));
            }
            let _ = self.concept_values.set(out);
        }
        Ok(self.concept_values.get().unwrap())
    }

    /// The id a `concept` tile stores for `concept`: the value id of its
    /// preferred label in the first of the session's languages it has one in,
    /// then English, then its lowest language tag, then a value id of unknown
    /// language (the lowest). `None` when the vocabulary gives the concept no
    /// value id: it is then stored under its own id.
    pub fn value_id_of(&self, concept: &str) -> Result<Option<String>, String> {
        let Some(values) = self.concept_values()?.of_concept.get(concept) else {
            return Ok(None);
        };
        let rank = |lang: &Option<String>| -> (usize, String) {
            match lang {
                Some(l) => {
                    let at = self
                        .languages
                        .iter()
                        .position(|want| l == want || l.starts_with(&format!("{want}-")))
                        .unwrap_or(self.languages.len() + usize::from(l != "en"));
                    (at, l.clone())
                }
                None => (self.languages.len() + 2, String::new()),
            }
        };
        Ok(values
            .iter()
            .min_by_key(|(lang, value)| (rank(lang), value.clone()))
            .map(|(_, v)| v.clone()))
    }

    /// The concept a stored id stands for: the concept of a label value id,
    /// or the id itself when it is not one (a concept stored under its own id).
    pub fn concept_of_value(&self, id: &str) -> String {
        self.concept_values()
            .ok()
            .and_then(|v| v.concept_of.get(id).cloned())
            .unwrap_or_else(|| id.to_string())
    }

    /// The concept id → label map hydration renders references with.
    pub fn labels(&self) -> Result<&HashMap<String, String>, String> {
        if self.labels.get().is_none() {
            // In the session's languages: a record's concept values then read as
            // `browse` and `find` label the same concepts.
            let langs: Vec<&str> = self.languages.iter().map(String::as_str).collect();
            let map = self
                .reader
                .concept_labels_in(&langs)
                .map_err(|e| e.to_string())?;
            let _ = self.labels.set(map);
        }
        Ok(self.labels.get().unwrap())
    }

    pub fn vocab(&self) -> Result<&Vocab, String> {
        if self.vocab.get().is_none() {
            let v = self.load_vocab()?;
            let _ = self.vocab.set(v);
        }
        Ok(self.vocab.get().unwrap())
    }

    fn load_vocab(&self) -> Result<Vocab, String> {
        let rows = self.reader.vocabulary().map_err(|e| e.to_string())?;
        let mut concepts: HashMap<String, ConceptInfo> = HashMap::new();
        let mut collections: BTreeMap<String, (String, usize)> = BTreeMap::new();
        // Labels in the preferred languages first, so the first preferred label
        // is the display label.
        let rank = |lang: &Option<String>| -> usize {
            lang.as_ref()
                .and_then(|l| {
                    self.languages
                        .iter()
                        .position(|want| l == want || l.starts_with(&format!("{want}-")))
                })
                .unwrap_or(self.languages.len())
        };
        let mut labels = rows.labels.clone();
        labels.sort_by_key(|l| rank(&l.lang));
        let mut notes: HashMap<String, Vec<String>> = HashMap::new();
        for l in &labels {
            if l.kind == "collection" {
                collections
                    .entry(l.concept_id.clone())
                    .or_insert_with(|| (l.text.clone(), 0));
                continue;
            }
            let info = concepts.entry(l.concept_id.clone()).or_default();
            if let Some(c) = &l.collection_id {
                if !info.collections.contains(c) {
                    info.collections.push(c.clone());
                }
            }
            // The parent in this collection: how a concept in two collections
            // keeps both chains.
            if let Some(p) = &l.parent_id {
                if *p != l.concept_id && !info.parents.contains(p) {
                    info.parents.push(p.clone());
                }
            }
            if l.text.trim().is_empty() {
                // A concept with no label: membership only.
                continue;
            }
            let kind = match l.kind.as_str() {
                "pref" => LabelKind::Preferred,
                "alt" => LabelKind::Alternative,
                "hidden" => LabelKind::Hidden,
                "note" => {
                    notes
                        .entry(l.concept_id.clone())
                        .or_default()
                        .push(l.text.clone());
                    continue;
                }
                _ => LabelKind::Alternative,
            };
            if !info.labels.iter().any(|(k, t)| *k == kind && *t == l.text) {
                info.labels.push((kind, l.text.clone()));
            }
            // An Irish label that leads with its article is also matched
            // without it (a hidden label: matched, never shown), as a guess
            // "the X" already finds an English "X". Only where the label says
            // it is Irish.
            if kind != LabelKind::Hidden
                && l.lang
                    .as_deref()
                    .is_some_and(|t| crate::lang::primary_of(t) == "ga")
            {
                if let Some(bare) = crate::lang::without_article(&l.text) {
                    if !info.labels.iter().any(|(_, t)| *t == bare) {
                        info.labels.push((LabelKind::Hidden, bare));
                    }
                }
            }
        }
        for (id, texts) in notes {
            concepts.entry(id).or_default().note = Some(texts.join(" "));
        }
        for info in concepts.values_mut() {
            // Stable: preferred labels (already language-ranked) first, hidden
            // labels last, so no display fallback ever lands on a hidden one.
            info.labels.sort_by_key(|(k, _)| match k {
                LabelKind::Preferred => 0,
                LabelKind::Hidden => 2,
                _ => 1,
            });
        }
        // Parents from the DFS intervals: the nearest enclosing interval. A
        // concept with several rows (one per collection it belongs to) gets a
        // parent from each. Rows of different layers lie in separate bands of
        // numbers, so a row's parent is always a row of its own layer.
        let mut rows_sorted: Vec<&ros_madair_duck::ConceptInterval> =
            rows.intervals.iter().collect();
        rows_sorted.sort_by(|a, b| {
            a.dfs_enter
                .cmp(&b.dfs_enter)
                .then(b.dfs_leave.cmp(&a.dfs_leave))
        });
        let mut stack: Vec<(i64, &str)> = Vec::new();
        for r in rows_sorted {
            while stack.last().is_some_and(|(leave, _)| *leave < r.dfs_enter) {
                stack.pop();
            }
            let info = concepts.entry(r.concept_id.clone()).or_default();
            if let Some((_, parent)) = stack.last() {
                if *parent != r.concept_id && !info.parents.iter().any(|p| p == parent) {
                    info.parents.push(parent.to_string());
                }
            }
            stack.push((r.dfs_leave, &r.concept_id));
        }
        // A collection is the parent of its members that have no parent inside it.
        let member_of: HashMap<String, Vec<String>> = concepts
            .iter()
            .map(|(id, info)| (id.clone(), info.collections.clone()))
            .collect();
        for (id, info) in concepts.iter_mut() {
            for c in member_of[id].iter() {
                if let Some(entry) = collections.get_mut(c) {
                    entry.1 += 1;
                } else {
                    collections.insert(c.clone(), (c.clone(), 1));
                }
                let has_parent_inside = info
                    .parents
                    .iter()
                    .any(|p| member_of.get(p).is_some_and(|cs| cs.contains(c)));
                if !has_parent_inside {
                    info.parents.push(collection_item_id(c));
                }
            }
        }
        let has_collections = rows.has_collections();
        let has_notes = rows.has_notes();
        let mut vocab = Vocab {
            source: rows.source,
            concepts,
            collections,
            has_collections,
            has_notes,
            index: Index::build(Vec::new(), &IndexOptions::default()),
        };
        let mut ids: Vec<&String> = vocab.concepts.keys().collect();
        ids.sort();
        let mut items: Vec<Item> = vocab
            .collections
            .keys()
            .map(|c| vocab.collection_item(c))
            .collect();
        items.extend(ids.into_iter().map(|id| vocab.item(id, true)));
        vocab.index = Index::build(items, &IndexOptions::default());
        Ok(vocab)
    }

    /// The vocabulary scope of a concept field (or of the same-named field in
    /// several models): declared ∪ observed, computed once per session.
    pub fn scope(&self, fields: &[(usize, usize)]) -> Result<Rc<Scope>, String> {
        let key = fields
            .iter()
            .map(|(m, f)| {
                format!(
                    "{}|{}",
                    self.models[*m].graph_id, self.models[*m].fields[*f].node_id
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        if let Some(s) = self.scopes.borrow().get(&key) {
            return Ok(s.clone());
        }
        let vocab = self.vocab()?;
        let rollup = self.reader.has_concept_catalog();
        let mut observed: HashMap<String, u64> = HashMap::new();
        let mut declared: HashSet<String> = HashSet::new();
        let mut declared_collection = None;
        let mut declared_usable = false;
        for (m, f) in fields {
            let model = &self.models[*m];
            let field = &model.fields[*f];
            if let Some(refusal) = self.denied(field) {
                return Err(refusal);
            }
            if self.reader.has_concept_store() {
                let query = Query {
                    model: model.graph_id.as_str().into(),
                    r#where: None,
                    measures: vec![Measure::CountRecords],
                    limit: None,
                };
                let (graph, linked) = self.graphs_around(*m);
                let spec = FacetSpec::Concept {
                    field: FieldRef::Alias(field.reference.clone()),
                    limit: None,
                    rollup,
                    under: None,
                };
                let res = self
                    .reader
                    .facet_counts_linked_expanding(
                        &query,
                        graph,
                        &linked,
                        &self.registry,
                        &self.expansion,
                        &[spec],
                    )
                    .map_err(|e| e.to_string())?;
                for b in res.facets.into_iter().flat_map(|f| f.buckets) {
                    if let FacetKey::Concept(id) = b.key {
                        *observed.entry(id).or_default() += b.count;
                    }
                }
            }
            if let Some(c) = &field.collection {
                declared_collection = Some(c.clone());
                if vocab.has_collections {
                    let members: Vec<&String> = vocab
                        .concepts
                        .iter()
                        .filter(|(_, info)| info.collections.contains(c))
                        .map(|(id, _)| id)
                        .collect();
                    declared_usable |= !members.is_empty();
                    declared.extend(members.into_iter().cloned());
                }
            }
        }
        // In scope, plus every ancestor (context, or itself in scope).
        let mut ids: Vec<String> = observed.keys().chain(declared.iter()).cloned().collect();
        ids.sort();
        ids.dedup();
        let mut all: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut open: Vec<String> = ids;
        while let Some(id) = open.pop() {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(info) = vocab.concepts.get(&id) {
                open.extend(info.parents.iter().cloned());
            }
            all.push(id);
        }
        all.sort();
        let items: Vec<Item> = all
            .iter()
            .map(|id| match id.strip_prefix("collection:") {
                Some(c) => vocab.collection_item(c),
                None => vocab.item(id, observed.contains_key(id) || declared.contains(id)),
            })
            .collect();
        let index = Index::build(items, &IndexOptions::default());
        let n = index.len();
        let mut scope = Scope {
            records: vec![0; n],
            declared: vec![false; n],
            observed: vec![false; n],
            declared_collection,
            declared_usable,
            observed_count: observed.len(),
            declared_count: declared.len(),
            rollup,
            index,
        };
        for i in 0..n {
            let id = &scope.index.item(i).id;
            if let Some(c) = observed.get(id) {
                scope.records[i] = *c;
                scope.observed[i] = true;
            }
            scope.declared[i] = declared.contains(id);
        }
        let scope = Rc::new(scope);
        self.scopes.borrow_mut().insert(key, scope.clone());
        Ok(scope)
    }

    /// The `source` block carried by every answer: what each layer's trust is,
    /// and, when text was searched, which layers have no text index.
    pub fn source(&self, text_used: bool) -> Value {
        let trust = self.reader.layer_trust();
        let layers: Vec<Value> = trust
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let state = match (&t.manifest, &t.trust) {
                    (ManifestStatus::Missing, _) => "no manifest (nothing checked)".to_string(),
                    (ManifestStatus::Unreadable(why), _) => format!("manifest unreadable (nothing checked): {why}"),
                    (_, HeadTrust::Verified { .. }) => "verified".to_string(),
                    (_, HeadTrust::Unsigned) => "unsigned".to_string(),
                    (_, HeadTrust::Slice { .. }) => "offline slice (device-signed)".to_string(),
                    (_, HeadTrust::Failed { reason }) => format!("failed: {reason}"),
                };
                // A layer is named by its label (`crate::stack`): its declared
                // name and its signer, never where it lies on disk. The
                // directory is given only under `--full-source`.
                let info = self.stack.layers.get(i);
                let mut o = json!({
                    "layer": info.map(|l| l.label.clone()).unwrap_or_else(|| format!("layer-{i}")),
                    "kind": if info.is_some_and(|l| l.remembered) { "remembered" } else { "published" },
                    "trust": state,
                });
                if let Some(n) = info.and_then(|l| l.name.as_ref()) {
                    o["name"] = json!(n);
                }
                if info.is_some_and(|l| l.remembered && !l.per_fact) {
                    o["facts_not_marked"] = json!("emitted before a layer carried its facts' notes and times: its values are not marked one by one");
                }
                // A remembered layer that does not declare the tier it is
                // stacked with (`DuckReader::tier_gaps`): said with every
                // answer, because its files may hold what the tier withholds.
                if let Some(gap) = self.reader.tier_gaps().iter().find(|g| g.rank == i) {
                    o["not_cut_for_this_tier"] = json!(format!(
                        "this remembered layer does not declare {} model(s) and {} field group(s) the stack's tier withholds: it was not written under this tier or cut for it, and its files may hold withheld values. What is not shown here is a reader's cut, not protection",
                        gap.models.len(),
                        gap.nodegroups.len()
                    ));
                }
                if self.wire.full.get() {
                    o["dir"] = json!(t.source);
                }
                let signers = t.signer_key_ids();
                if !signers.is_empty() {
                    o["signers"] = json!(signers);
                }
                if !t.snapshot_id.is_empty() {
                    o["snapshot"] = json!(t.snapshot_id);
                }
                o
            })
            .collect();
        let mut out = json!({ "layers": layers });
        // Models a layer's tier excludes: anything addressed to one is refused.
        let mut excluded: Vec<String> = self.reader.excluded_models().into_iter().collect();
        if !excluded.is_empty() {
            excluded.sort();
            out["excluded_models"] = json!(excluded);
        }
        // Say what vocabulary detail these layers carry when it is less than all of it.
        let has_store = self.reader.has_concept_store();
        match (
            self.reader.has_concept_labels(),
            self.reader.has_concept_catalog(),
        ) {
            (true, _) => {}
            (false, true) => {
                out["vocabulary"] = json!("catalogue only: one label per concept; no collections, alternative labels or scope notes, so a field's vocabulary is what its records use");
            }
            (false, false) if has_store => {
                out["vocabulary"] = json!("none carried by these layers (an offline slice carries none): concepts are known by id only, a field's vocabulary is what its records use, and broader/narrower terms are not available");
            }
            (false, false) => {}
        }
        if text_used {
            let gaps = self.reader.text_unindexed();
            if !gaps.is_empty() {
                out["text_unindexed"] = Value::Array(
                    gaps.iter()
                        .map(|g| {
                            let model = self
                                .model_index(&g.store)
                                .map(|m| self.models[m].name.clone())
                                .unwrap_or_else(|| g.store.clone());
                            json!({"layer": g.layer, "model": model})
                        })
                        .collect(),
                );
                out["text_note"] = json!("text matches are not exhaustive: the layers listed hold records with no text index");
            }
        }
        out
    }
}
