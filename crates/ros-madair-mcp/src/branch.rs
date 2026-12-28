// SPDX-License-Identifier: AGPL-3.0-or-later
//! `graft`: extend a model, in the caller's memory layer, with a branch from
//! the library the base publishes. See `docs/design/branch-graft.md`.
//!
//! A record keeps its one model and its id. When what an agent learns does not
//! fit the model's fields, it does not move the record to another model: it
//! grafts a published branch (an alizarin graph with `isresource = false`)
//! into the model and files the value under the grafted fields with
//! `remember`.
//!
//! # The library (`--branches <dir>`, with `--ontology <file>`)
//!
//! A directory of branch graph files, one branch per `*.json`. Each is checked
//! ONCE, when the server starts, against the ontology the server was given
//! ([`Ontology`]: RDFS/XML, read with alizarin's `OntologyValidator`):
//! published; not a resource model; a root field group with a stated
//! cardinality; every node an alias and a class the ontology has; every edge a
//! property, valid for the classes at its two ends. A branch that fails is
//! NOT OFFERED and the reason is reported (stderr at start, `overview`). So
//! are two entries of one graph id, and a branch whose graph id is a model's:
//! alizarin derives a graph id from the NAME alone, so a branch and a model of
//! one name are one id.
//!
//! # Literal classes, and the base's own models
//!
//! A class is LITERAL (a value, not an entity) when it is a subclass of
//! `rdfs:Literal`. alizarin's validator (alizarin-core 2.0.0-alpha.154 on)
//! knows this, and declares the six CIDOC CRM primitive value classes, which
//! the published CRM RDFS leaves out, whenever the ontology loaded defines a
//! term of the CRM namespace; there is no switch for it. [`Ontology::check`]
//! still puts the rule in its own words in front of the validator (a literal
//! class is valid only under a property whose range is literal, only a
//! literal class is valid there, and a literal class has no properties of its
//! own), so that a refusal says which of the three it is. To know which
//! classes are literal it reads the same six from an embedded file
//! ([`CRM_PRIMITIVES`]) under the same condition alizarin uses.
//!
//! The head does not name or sign an ontology, so "the base's ontology" is
//! the one the operator supplies. The only tie between the two is
//! [`check_base`], run at start: every node and edge of the base's own models
//! is checked by the rule a graft is. Where they disagree, NOTHING is grafted
//! ([`BaseCheck::agrees`]); the server otherwise runs as it did.
//!
//! # What alizarin checks, and what this module adds
//!
//! From alizarin-core 2.0.0-alpha.154 `GraphMutation::AddSubgraph`, given a
//! validator, checks the attaching edge and every edge inside the branch;
//! with `strict_ontology` it refuses a missing class or property; it refuses
//! the same branch a second time at the same node; and with
//! `AliasClash::Refuse` it refuses an alias the model already uses instead of
//! renaming it `…_n1`. [`plan`] is the one place a graft is decided, for the
//! tool and for replay alike, and it asks alizarin for all four. In front of
//! them it keeps its own refusals where they say more than alizarin's:
//!
//! - an empty property; an attach node with no class; an attaching edge the
//!   ontology refuses. The refusal names the property's declared domain and
//!   range and the properties that WOULD be valid between the two;
//! - a branch already in the model: at this node by another property, in
//!   another version, only partly, or at another node. The last is this
//!   server's rule, not alizarin's: ids are salted by the attach node, so
//!   alizarin would accept a second copy elsewhere as separate fields;
//! - a branch alias the model already uses, naming every one.
//!
//! A graft is always made with **no id suffix and no alias prefix**, so two
//! layers that graft the same branch file into the same model at the same
//! node hold the same field ids ([`alizarin_core::grafted_id`], whose
//! derivation alizarin states is stable), and their values read as one field.
//!
//! # The journal, and replay
//!
//! A graft is one line of the memory journal ([`crate::memory::Graft`]): the
//! branch (name, graph id, publication id, the SHA-256 of its file), the host
//! model, the attach node, the property, the time and the reason. Nothing
//! else is stored: **no manifest key, no file in the head, `FORMAT_VERSION`
//! unchanged**. At every start the server replays the journal's grafts over
//! the model graphs it was handed ([`Session::replay_grafts`]) and refuses to
//! attach the memory, saying why, when one cannot be replayed exactly: no
//! library, the branch gone or no longer offered, its file changed (the hash:
//! a publication id made by alizarin 154 on changes with the content, but a
//! file says whatever id it was given), the model or the attach node gone.
//! An edge the ontology no longer allows does NOT stop it: a replay is not
//! checked against the ontology, and `overview` says what no longer fits
//! ([`crate::drift`]).
//!
//! # What another reader sees
//!
//! The schema carrier (how a layer's schema change reaches other readers) is
//! stage 5 of `schema-realignment.md` and is not built. A reader of the
//! emitted layer that was handed the base's graphs does not know the grafted
//! fields. What it CAN know without a format change, and now says in
//! `overview` ([`Session::schema_gaps`]): that the layer's journal, where it
//! lies beside the layer, names a graft the handed graphs do not carry; and
//! how many of the layer's remembered values sit under field groups no handed
//! graph has (from the layer's fact store).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use alizarin_core::graph::{StaticGraph, StaticNode};
use alizarin_core::graph_mutator::{
    apply_mutations, grafted_id, AddSubgraphParams, AliasClash, GraftedItem, GraphMutation,
    MutatorOptions,
};
use alizarin_core::ontology::{OntologyValidationDetail, OntologyValidator};
use rio_api::model::{Subject, Term};
use rio_api::parser::TriplesParser;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use ros_madair_duck::OntologyExpansion;

use std::rc::Rc;
use std::sync::Arc;

use crate::memory::{Graft, SchemaChange};
use crate::session::{Model, Session};

const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const RDF_PROPERTY: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#Property";
const RDFS_DOMAIN: &str = "http://www.w3.org/2000/01/rdf-schema#domain";
const RDFS_RANGE: &str = "http://www.w3.org/2000/01/rdf-schema#range";
const RDFS_SUBCLASS_OF: &str = "http://www.w3.org/2000/01/rdf-schema#subClassOf";
const RDFS_SUBPROPERTY_OF: &str = "http://www.w3.org/2000/01/rdf-schema#subPropertyOf";
const OWL_INVERSE_OF: &str = "http://www.w3.org/2002/07/owl#inverseOf";
const RDFS_LITERAL: &str = "http://www.w3.org/2000/01/rdf-schema#Literal";

/// The CIDOC CRM namespace: for an ontology that defines a term in it the
/// six primitive value classes are literal classes (alizarin declares them).
pub const CRM_NAMESPACE: &str = "http://www.cidoc-crm.org/cidoc-crm/";
/// The six CRM primitive value classes as subclasses of `rdfs:Literal`
/// (RDFS/XML), as alizarin declares them: read here only so that this module
/// knows which classes are literal. It is not handed to the validator.
pub const CRM_PRIMITIVES: &str = include_str!("../ontology/crm-primitives.rdfs");

/// Valid properties a refusal names at most.
pub(crate) const PROPERTIES_NAMED: usize = 12;
/// Problems of one branch a rejection names at most.
const PROBLEMS_NAMED: usize = 4;
/// Disagreements between the base's models and the ontology `overview` lists at most.
const DISAGREEMENTS_NAMED: usize = 5;

/// The last path segment (or fragment) of a URI, for a message.
pub fn short(uri: &str) -> &str {
    uri.rsplit(['/', '#'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(uri)
}

pub(crate) fn shorts<'a>(uris: impl IntoIterator<Item = &'a String>) -> String {
    let list: Vec<&str> = uris.into_iter().map(|u| short(u)).collect();
    if list.is_empty() {
        "none".to_string()
    } else {
        list.join(", ")
    }
}

/// What a link or a term field may point at, as this session knows it: its models,
/// and the term lists its vocabulary names. From alizarin alpha.155 (the realign
/// hand-off, item 4) a strict mutation refuses a field that points at anything
/// else, so `graft` and `extend` give alizarin what the session holds.
///
/// A REPLAY of a journal line is not checked against the ontology at all
/// ([`Targets::as_made`]): no targets, not strict, and no validator, so neither
/// what its links point at NOR the edge it hangs by is looked at. The line was
/// checked when it was made, and the base may have drifted since (the host or
/// a target reclassed, a term list gone). The replay is structural: the node
/// it attaches to must be there, and the ids must come out as journalled. It
/// must still read the layer's facts; what no longer fits is said in
/// `overview` ([`crate::drift`]), not by refusing the memory.
#[derive(Clone)]
pub struct Targets {
    graphs: Vec<Arc<StaticGraph>>,
    concepts: Option<Arc<alizarin_core::rdm_cache::RdmCache>>,
    strict: bool,
}

impl Targets {
    /// What the link and term fields among `nodes` point at, and no more: the
    /// model graphs their links name, and, only where one of them can be a
    /// term field, the term lists the head's vocabulary names. A failed read
    /// of the vocabulary is an error, not an empty list (alizarin would then
    /// refuse a term field as pointing at an unknown list).
    ///
    /// A model the tier withholds is given like any other: a branch may link
    /// to one, and alizarin must find it. That its class fits is the caller's
    /// to check first, in words that name nothing withheld
    /// ([`withheld_link_misfit`]).
    pub fn for_nodes<'a>(
        s: &Session,
        nodes: impl IntoIterator<Item = &'a StaticNode>,
    ) -> Result<Self, String> {
        use alizarin_core::rdm_cache::{RdmCache, RdmCollection};
        // Datatypes that never take a term list (alizarin's `node_targets`).
        const NO_LIST: [&str; 10] = [
            "duration",
            "relative-time",
            "semantic",
            "string",
            "number",
            "date",
            "edtf",
            "boolean",
            "resource-instance",
            "resource-instance-list",
        ];
        let (mut models, mut terms) = (BTreeSet::new(), false);
        for n in nodes {
            models.extend(
                ros_madair_handlers::ontology::link_declared_targets(n)
                    .into_iter()
                    .map(String::from),
            );
            terms |= !NO_LIST.contains(&n.datatype.as_str());
        }
        let graphs = s
            .models
            .iter()
            .filter(|m| models.contains(&m.graph_id))
            .map(|m| Arc::new(m.graph.clone()))
            .collect();
        let mut ids = BTreeSet::new();
        if terms {
            let rows = s.reader.vocabulary().map_err(|e| format!("the vocabulary could not be read, so the term lists a field may use are not known: {e}"))?;
            for l in &rows.labels {
                if l.kind == "collection" {
                    ids.insert(l.concept_id.clone());
                }
                if let Some(c) = &l.collection_id {
                    ids.insert(c.clone());
                }
            }
        }
        let concepts = (!ids.is_empty()).then(|| {
            let mut cache = RdmCache::new();
            for id in ids {
                cache.add_collection(RdmCollection::new(id));
            }
            Arc::new(cache)
        });
        Ok(Targets {
            graphs,
            concepts,
            strict: true,
        })
    }

    /// For one link field to the models `to` (graph ids), or a field that points at nothing.
    pub fn for_models(s: &Session, to: &[String]) -> Self {
        let graphs = s
            .models
            .iter()
            .filter(|m| to.contains(&m.graph_id))
            .map(|m| Arc::new(m.graph.clone()))
            .collect();
        Targets {
            graphs,
            concepts: None,
            strict: true,
        }
    }

    /// And the one collection a term field takes its terms from (its id), so
    /// that alizarin finds the list the field's config names.
    pub fn with_collection(mut self, collection: Option<&str>) -> Self {
        use alizarin_core::rdm_cache::{RdmCache, RdmCollection};
        if let Some(id) = collection {
            let mut cache = RdmCache::new();
            cache.add_collection(RdmCollection::new(id.to_string()));
            self.concepts = Some(Arc::new(cache));
        }
        self
    }

    /// For replaying a journal line: nothing is checked against the ontology (see the type).
    pub fn as_made() -> Self {
        Targets {
            graphs: Vec::new(),
            concepts: None,
            strict: false,
        }
    }

    pub(crate) fn strict(&self) -> bool {
        self.strict
    }

    /// alizarin's validator for this mutation: the ontology's when the line is
    /// being made, none when it is replayed.
    pub(crate) fn validator(&self, ontology: &Ontology) -> Option<Arc<OntologyValidator>> {
        self.strict.then(|| ontology.validator())
    }

    /// The two fields of alizarin's options this fills.
    pub(crate) fn given(
        &self,
    ) -> (
        Vec<Arc<StaticGraph>>,
        Option<Arc<alizarin_core::rdm_cache::RdmCache>>,
    ) {
        (self.graphs.clone(), self.concepts.clone())
    }
}

/// The ontology grafts are validated against: alizarin's validator over the
/// RDFS files the server was given, each property's DECLARED domain and range
/// (the validator keeps them private; a refusal names them), and the classes
/// that are literal (for the wording of a refusal).
pub struct Ontology {
    /// Shared: alizarin's mutator takes it by `Arc` (from alpha.155), so a checked mutation does not copy it.
    validator: Arc<OntologyValidator>,
    /// property → (declared domains, declared ranges)
    properties: BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)>,
    /// `rdfs:Literal` and every class below it.
    literal: BTreeSet<String>,
    /// Whether the ontology defines the CRM namespace, and so has the six
    /// CRM primitive value classes.
    crm_primitives: bool,
    /// class → its direct superclasses, as declared.
    class_parents: BTreeMap<String, BTreeSet<String>>,
    /// property → its direct super-properties, as declared.
    property_parents: BTreeMap<String, BTreeSet<String>>,
    /// `owl:inverseOf` pairs, as declared.
    inverses: Vec<(String, String)>,
}

/// Each term with everything beneath it, from the direct parents declared.
fn beneath(
    terms: &BTreeSet<&str>,
    parents: &BTreeMap<String, BTreeSet<String>>,
) -> std::collections::HashMap<String, Vec<String>> {
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (child, ps) in parents {
        for p in ps {
            children.entry(p.as_str()).or_default().push(child.as_str());
        }
    }
    terms
        .iter()
        .map(|&t| {
            let mut seen: BTreeSet<&str> = BTreeSet::new();
            let mut todo: Vec<&str> = children.get(t).cloned().unwrap_or_default();
            while let Some(c) = todo.pop() {
                if c != t && seen.insert(c) {
                    todo.extend(children.get(c).into_iter().flatten().copied());
                }
            }
            (t.to_string(), seen.into_iter().map(String::from).collect())
        })
        .collect()
}

/// Add `more` to `into`: lists are united, an inverse already given is kept.
pub fn extend_expansion(into: &mut OntologyExpansion, more: OntologyExpansion) {
    for (from, to) in [
        (more.sub_classes, &mut into.sub_classes),
        (more.sub_properties, &mut into.sub_properties),
    ] {
        for (k, list) in from {
            let have = to.entry(k).or_default();
            for x in list {
                if !have.contains(&x) {
                    have.push(x);
                }
            }
        }
    }
    for (p, q) in more.inverse_properties {
        if !into.inverse_properties.contains_key(&p) && !into.inverse_properties.contains_key(&q) {
            into.inverse_properties.insert(p, q);
        }
    }
}

/// What this module reads from the RDFS itself, beside alizarin.
#[derive(Default)]
struct Declared {
    properties: BTreeMap<String, (BTreeSet<String>, BTreeSet<String>)>,
    /// class → its direct superclasses
    parents: BTreeMap<String, BTreeSet<String>>,
    /// property → its direct super-properties
    property_parents: BTreeMap<String, BTreeSet<String>>,
    /// `owl:inverseOf` pairs
    inverses: Vec<(String, String)>,
    /// Whether a term of the CRM namespace is defined.
    crm: bool,
}

impl Declared {
    fn read(&mut self, xml: &str) -> Result<(), String> {
        rio_xml::RdfXmlParser::new(xml.as_bytes(), None)
            .parse_all(&mut |t| {
                let Subject::NamedNode(s) = t.subject else {
                    return Ok(());
                };
                self.crm |= s.iri.starts_with(CRM_NAMESPACE);
                if let Term::NamedNode(o) = t.object {
                    match t.predicate.iri {
                        RDF_TYPE if o.iri == RDF_PROPERTY => {
                            self.properties.entry(s.iri.to_string()).or_default();
                        }
                        RDFS_DOMAIN => {
                            self.properties
                                .entry(s.iri.to_string())
                                .or_default()
                                .0
                                .insert(o.iri.to_string());
                        }
                        RDFS_RANGE => {
                            self.properties
                                .entry(s.iri.to_string())
                                .or_default()
                                .1
                                .insert(o.iri.to_string());
                        }
                        RDFS_SUBCLASS_OF => {
                            self.parents
                                .entry(s.iri.to_string())
                                .or_default()
                                .insert(o.iri.to_string());
                        }
                        RDFS_SUBPROPERTY_OF => {
                            self.property_parents
                                .entry(s.iri.to_string())
                                .or_default()
                                .insert(o.iri.to_string());
                        }
                        OWL_INVERSE_OF => {
                            self.inverses.push((s.iri.to_string(), o.iri.to_string()))
                        }
                        _ => {}
                    }
                }
                Ok(()) as Result<(), rio_xml::RdfXmlError>
            })
            .map_err(|e| format!("Ontology parse error: {e}"))
    }
}

impl Ontology {
    /// The ontology of these RDFS/XML files, base first. Where one of them
    /// defines a term of the CRM namespace the six CRM primitive value
    /// classes are literal classes: alizarin's validator declares them.
    pub fn from_rdfs_xml(files: &[&str]) -> Result<Ontology, String> {
        let mut declared = Declared::default();
        for xml in files {
            declared.read(xml)?;
        }
        let crm_primitives = declared.crm;
        if crm_primitives {
            declared.read(CRM_PRIMITIVES)?;
        }
        let validator =
            Arc::new(OntologyValidator::from_rdfs_xml(files).map_err(|e| e.to_string())?);
        let mut literal = BTreeSet::from([RDFS_LITERAL.to_string()]);
        loop {
            let before = literal.len();
            for (class, parents) in &declared.parents {
                if parents.iter().any(|p| literal.contains(p)) {
                    literal.insert(class.clone());
                }
            }
            if literal.len() == before {
                break;
            }
        }
        Ok(Ontology {
            validator,
            properties: declared.properties,
            literal,
            crm_primitives,
            class_parents: declared.parents,
            property_parents: declared.property_parents,
            inverses: declared.inverses,
        })
    }

    /// The ontology's hierarchy as the lists the query side reads
    /// ([`OntologyExpansion`]): every class with ALL the classes beneath it,
    /// every property with all its sub-properties (both closed transitively;
    /// a term with nothing beneath it has an empty list, so the lists also
    /// say which terms the ontology has), and the declared inverses. A
    /// property the files do not place under another (an extension term
    /// with no `rdfs:subPropertyOf`) is reached by its own name only.
    pub fn expansion(&self) -> OntologyExpansion {
        let mut classes: BTreeSet<&str> = BTreeSet::new();
        for (c, ps) in &self.class_parents {
            classes.insert(c);
            classes.extend(ps.iter().map(String::as_str));
        }
        let mut properties: BTreeSet<&str> = self.properties.keys().map(String::as_str).collect();
        for (domains, ranges) in self.properties.values() {
            classes.extend(domains.iter().chain(ranges).map(String::as_str));
        }
        for (p, ps) in &self.property_parents {
            properties.insert(p);
            properties.extend(ps.iter().map(String::as_str));
        }
        let mut inverse_properties: std::collections::HashMap<String, String> = Default::default();
        for (p, q) in &self.inverses {
            if p != q && !inverse_properties.contains_key(p) && !inverse_properties.contains_key(q)
            {
                inverse_properties.insert(p.clone(), q.clone());
            }
        }
        OntologyExpansion {
            sub_classes: beneath(&classes, &self.class_parents),
            sub_properties: beneath(&properties, &self.property_parents),
            inverse_properties,
        }
    }

    /// Read RDFS/XML files, base first (a later file may extend an earlier).
    pub fn load(files: &[PathBuf]) -> Result<Ontology, String> {
        let texts: Vec<String> = files
            .iter()
            .map(|f| {
                std::fs::read_to_string(f)
                    .map_err(|e| format!("reading the ontology {}: {e}", f.display()))
            })
            .collect::<Result<_, _>>()?;
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        Ontology::from_rdfs_xml(&refs)
    }

    /// Whether `class` is a value class: `rdfs:Literal` or a class below it.
    pub fn is_literal(&self, class: &str) -> bool {
        self.literal.contains(class)
    }

    /// "6 literal classes (the CIDOC CRM primitive value classes among them)", for the start-up line.
    pub fn literal_said(&self) -> String {
        let declared = self.literal.len() - 1;
        format!(
            "{declared} literal class{}{}",
            if declared == 1 { "" } else { "es" },
            if self.crm_primitives {
                " (the CIDOC CRM primitive value classes among them)"
            } else {
                ""
            }
        )
    }

    pub fn classes(&self) -> usize {
        self.validator.class_count()
    }

    pub fn property_count(&self) -> usize {
        self.properties.len()
    }

    pub fn has_class(&self, class: &str) -> bool {
        self.validator.is_valid_class(class)
    }

    /// The declared domain and range of `property`; `None` when the ontology
    /// has no such property.
    pub fn declared(&self, property: &str) -> Option<&(BTreeSet<String>, BTreeSet<String>)> {
        self.properties.get(property)
    }

    /// Whether `property` may run from a node of `domain` classes to one of
    /// `range` classes. Stricter than alizarin's own call, which passes an
    /// empty property or a classless end: here both are refusals.
    ///
    /// The literal rule comes first, over the classes the ontology has (one
    /// it lacks is alizarin's to name); alizarin decides everything else,
    /// the domain and WHICH literal class a literal range takes included.
    pub fn check(&self, domain: &[String], property: &str, range: &[String]) -> Result<(), String> {
        let named = |c: &[String]| c.iter().any(|x| !x.trim().is_empty());
        if property.trim().is_empty() {
            return Err("no ontology property".into());
        }
        if !named(domain) || !named(range) {
            return Err("a node without an ontology class".into());
        }
        if self.declared(property).is_none() {
            return Err(format!("the ontology has no property '{property}'"));
        }
        self.literal_rule(domain, property, range)?;
        self.validator
            .validate_edge_multi(domain, property, range)
            .map_err(|d| match d {
                OntologyValidationDetail::UnknownClass(c) => {
                    format!("the ontology has no class '{c}'")
                }
                other => other.to_string(),
            })
    }

    /// What alizarin cannot decide yet (hand-off item 11): a literal class has
    /// no properties of its own; a property whose range is literal takes
    /// literal classes only; any other property takes none.
    fn literal_rule(
        &self,
        domain: &[String],
        property: &str,
        range: &[String],
    ) -> Result<(), String> {
        let literal = |c: &&String| self.is_literal(c);
        let p = short(property);
        if let Some(c) = domain.iter().find(literal) {
            return Err(format!("{} is a literal class (a value): it cannot be the domain of {p}, or of any property", short(c)));
        }
        let ranges = self.declared(property).map(|d| &d.1);
        if ranges.is_some_and(|r| r.iter().any(|c| self.is_literal(c))) {
            if let Some(c) = range
                .iter()
                .find(|c| self.has_class(c) && !self.is_literal(c))
            {
                return Err(format!(
                    "{p} takes a literal ({}), not {}",
                    shorts(&self.literal),
                    short(c)
                ));
            }
        } else if let Some(c) = range.iter().find(literal) {
            return Err(format!(
                "{} is a literal class (a value), and {p} does not take a literal (declared range: {})",
                short(c),
                ranges.map(shorts).unwrap_or_else(|| "none".into())
            ));
        }
        Ok(())
    }

    /// Every property the ontology lets run from `domain` to `range`.
    pub fn valid_between(&self, domain: &[String], range: &[String]) -> Vec<&str> {
        self.properties
            .keys()
            .filter(|p| self.check(domain, p, range).is_ok())
            .map(String::as_str)
            .collect()
    }

    /// The validator, for a mutation alizarin checks (shared, not copied).
    pub(crate) fn validator(&self) -> Arc<OntologyValidator> {
        Arc::clone(&self.validator)
    }

    /// Every class the files name: declared, a superclass, or a domain or
    /// range (the literal classes among them).
    pub fn class_names(&self) -> BTreeSet<&str> {
        let mut classes: BTreeSet<&str> = self.literal.iter().map(String::as_str).collect();
        for (c, ps) in &self.class_parents {
            classes.insert(c);
            classes.extend(ps.iter().map(String::as_str));
        }
        for (domains, ranges) in self.properties.values() {
            classes.extend(domains.iter().chain(ranges).map(String::as_str));
        }
        classes.retain(|c| self.has_class(c));
        classes
    }

    /// Every property the files declare.
    pub fn property_names(&self) -> impl Iterator<Item = &str> {
        self.properties.keys().map(String::as_str)
    }

    /// "'p' is declared from A to B", for a refusal.
    pub(crate) fn declared_said(&self, property: &str) -> String {
        match self.declared(property) {
            Some((domains, ranges)) => format!(
                "'{}' is declared from {} to {}",
                short(property),
                shorts(domains),
                shorts(ranges)
            ),
            None => format!("the ontology has no property '{property}'"),
        }
    }

    /// "Valid from here to this branch: …", for a refusal.
    fn valid_said(&self, domain: &[String], range: &[String]) -> String {
        let valid = self.valid_between(domain, range);
        if valid.is_empty() {
            return format!("The ontology has no property that runs from {} to {}, so this branch cannot be attached here", shorts(domain), shorts(range));
        }
        let shown = &valid[..valid.len().min(PROPERTIES_NAMED)];
        format!(
            "Valid from {} to {}: {}{}",
            shorts(domain),
            shorts(range),
            shown.join(", "),
            if shown.len() < valid.len() {
                format!(" and {} more", valid.len() - shown.len())
            } else {
                String::new()
            }
        )
    }
}

/// One branch on offer.
pub struct Branch {
    pub name: String,
    pub graph: StaticGraph,
    pub graph_id: String,
    /// alizarin's origin mark; a function of the graph id alone.
    pub publication: String,
    /// SHA-256 of the file, hex.
    pub sha256: String,
    pub file: PathBuf,
    pub root_classes: Vec<String>,
    /// Whether a record may hold several of it (the root field group's cardinality is `n`).
    pub many: bool,
}

/// A library entry that is not offered, and why.
#[derive(Debug, Clone)]
pub struct Rejected {
    pub file: String,
    pub name: Option<String>,
    pub graph_id: Option<String>,
    pub why: String,
}

/// The ontology the server was given, and the base's own models checked
/// against it ([`check_base`]). The session holds it whether or not a branch
/// library is attached: `graft` and `extend` are both decided by it.
pub struct Checked {
    pub ontology: Rc<Ontology>,
    pub base: BaseCheck,
}

pub struct Library {
    pub dir: PathBuf,
    /// The session's ontology ([`Checked`]).
    pub ontology: Rc<Ontology>,
    pub branches: Vec<Branch>,
    pub rejected: Vec<Rejected>,
    /// The base's own models against the ontology ([`check_base`]).
    pub base: BaseCheck,
}

/// One way the base's models disagree with the ontology, and how often.
#[derive(Debug, Clone)]
pub struct Disagreement {
    pub why: String,
    pub count: usize,
    /// Where it was first met: `Model: 'alias'` or `Model: 'a' -> 'b'`.
    pub first: String,
    /// The same two, over the places the caller's tier lets it read.
    pub shown: usize,
    pub first_shown: Option<String>,
}

/// The base's own models, checked against the ontology the server was given.
/// The head names no ontology, so this is the only tie between the two.
#[derive(Debug, Clone, Default)]
pub struct BaseCheck {
    pub models: usize,
    pub nodes: usize,
    pub edges: usize,
    /// A class or property the ontology lacks, or an edge its rule refuses.
    /// Any of these and nothing is grafted.
    pub disagreements: Vec<Disagreement>,
    /// Nodes with no class and edges with no property: nothing to check.
    /// Counted and reported; they do NOT block (a base may predate the rule).
    pub without_class: usize,
    pub without_property: usize,
    pub ms: f64,
}

impl BaseCheck {
    /// Whether grafting is offered: nothing in the base disagrees.
    pub fn agrees(&self) -> bool {
        self.disagreements.is_empty()
    }

    pub fn failing(&self) -> usize {
        self.disagreements.iter().map(|d| d.count).sum()
    }

    fn unchecked_said(&self) -> String {
        if self.without_class + self.without_property == 0 {
            return String::new();
        }
        format!("; {} nodes have no class and {} edges no property (not checked, and not counted against it)", self.without_class, self.without_property)
    }

    fn checked_said(&self) -> String {
        format!(
            "{} nodes and {} edges of {} models",
            self.nodes, self.edges, self.models
        )
    }

    /// One sentence on why nothing is grafted.
    fn refusal(&self) -> String {
        format!(
            "grafting is NOT OFFERED: the models this server reads disagree with the ontology it was given (--ontology) in {} places ({} kinds), so that ontology is not taken to be the one the base was built against, and nothing is grafted on the strength of it. `overview` lists them under \"memory\".\"branches\"",
            self.failing(),
            self.disagreements.len()
        )
    }

    /// The same, for `extend`.
    pub(crate) fn extend_refusal(&self) -> String {
        format!(
            "extending is NOT OFFERED: the models this server reads disagree with the ontology it was given (--ontology) in {} places ({} kinds), so that ontology is not taken to be the one the base was built against, and no field is added on the strength of it. `overview` lists them under \"memory\".\"base_ontology\"",
            self.failing(),
            self.disagreements.len()
        )
    }

    /// Everything, for the operator (stderr at start).
    pub fn report(&self) -> Vec<String> {
        let mut out = vec![format!(
            "the base's models checked against it in {:.1} ms: {}, {}{}",
            self.ms,
            self.checked_said(),
            if self.agrees() {
                "all agree".to_string()
            } else {
                format!(
                    "{} DISAGREE ({} kinds)",
                    self.failing(),
                    self.disagreements.len()
                )
            },
            self.unchecked_said()
        )];
        for d in &self.disagreements {
            out.push(format!("{} x {} (first: {})", d.count, d.why, d.first));
        }
        if !self.agrees() {
            out.push(self.refusal());
        }
        out
    }

    /// For `overview`: one line when the base agrees; when it does not, the
    /// count and the first few disagreements the caller's tier lets it see.
    pub(crate) fn overview_json(&self) -> Value {
        if self.agrees() {
            return json!(format!(
                "{} agree with the ontology this server was given{}",
                self.checked_said(),
                self.unchecked_said()
            ));
        }
        let shown: Vec<&Disagreement> = self.disagreements.iter().filter(|d| d.shown > 0).collect();
        let listed: Vec<Value> = shown
            .iter()
            .take(DISAGREEMENTS_NAMED)
            .map(|d| json!({"why": d.why, "count": d.shown, "first": d.first_shown}))
            .collect();
        let seen: usize = shown.iter().map(|d| d.shown).sum();
        let mut o = json!({
            "checked": self.checked_said(),
            "disagree": seen,
            "kinds": shown.len(),
            "first": listed,
        });
        if self.failing() > seen {
            o["withheld"] = json!(format!(
                "{} more are in models or field groups this tier does not show",
                self.failing() - seen
            ));
        }
        if self.without_class + self.without_property > 0 {
            o["not_checked"] = json!({"nodes_without_class": self.without_class, "edges_without_property": self.without_property});
        }
        o
    }
}

/// Check the base's own models against `ontology`, by the rule a graft is
/// checked by: every class a node has is in the ontology (literal classes
/// counted), every property an edge has is in it and valid for the classes at
/// its two ends. `models`: `(name, graph, whether the caller's tier withholds
/// the model)`; `excluded`: the field groups the tier withholds.
pub fn check_base(
    ontology: &Ontology,
    models: &[(&str, &StaticGraph, bool)],
    excluded: &HashSet<String>,
) -> BaseCheck {
    let started = Instant::now();
    let mut out = BaseCheck {
        models: models.len(),
        ..Default::default()
    };
    let mut found: BTreeMap<String, Disagreement> = BTreeMap::new();
    let mut note = |why: String, at: String, hidden: bool| {
        let d = found.entry(why.clone()).or_insert_with(|| Disagreement {
            why,
            count: 0,
            first: at.clone(),
            shown: 0,
            first_shown: None,
        });
        d.count += 1;
        if !hidden {
            d.shown += 1;
            d.first_shown.get_or_insert(at);
        }
    };
    for (model, graph, denied) in models {
        let nodes = graph.nodes_slice();
        let hidden = |n: &StaticNode| {
            *denied
                || n.nodegroup_id
                    .as_ref()
                    .is_some_and(|g| excluded.contains(g))
        };
        let by_id: BTreeMap<&str, &StaticNode> =
            nodes.iter().map(|n| (n.nodeid.as_str(), n)).collect();
        out.nodes += nodes.len();
        for n in nodes {
            let classes = classes_of(n);
            if classes.is_empty() {
                out.without_class += 1;
            }
            for c in classes.iter().filter(|c| !ontology.has_class(c)) {
                note(
                    format!("the ontology has no class '{c}'"),
                    format!("{model}: '{}'", alias_or_id(n)),
                    hidden(n),
                );
            }
        }
        out.edges += graph.edges_slice().len();
        for e in graph.edges_slice() {
            let (Some(from), Some(to)) = (
                by_id.get(e.domainnode_id.as_str()),
                by_id.get(e.rangenode_id.as_str()),
            ) else {
                continue;
            };
            let at = || format!("{model}: '{}' -> '{}'", alias_or_id(from), alias_or_id(to));
            let hidden = hidden(from) || hidden(to);
            let property = e.ontologyproperty.as_deref().unwrap_or("").trim();
            if property.is_empty() {
                out.without_property += 1;
                continue;
            }
            if ontology.declared(property).is_none() {
                note(
                    format!("the ontology has no property '{property}'"),
                    at(),
                    hidden,
                );
                continue;
            }
            let (domain, range) = (classes_of(from), classes_of(to));
            // An end with no class is counted above; one with a class the
            // ontology lacks is named above.
            if domain.is_empty()
                || range.is_empty()
                || domain.iter().chain(&range).any(|c| !ontology.has_class(c))
            {
                continue;
            }
            if let Err(why) = ontology.check(&domain, property, &range) {
                note(why, at(), hidden);
            }
        }
    }
    out.disagreements = found.into_values().collect();
    out.disagreements
        .sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.why.cmp(&b.why)));
    out.ms = started.elapsed().as_secs_f64() * 1e3;
    out
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub(crate) fn classes_of(node: &StaticNode) -> Vec<String> {
    ros_madair_handlers::ontology::node_classes(node)
}

/// The root of a branch as alizarin's `AddSubgraph` picks it.
fn root_of(graph: &StaticGraph) -> &StaticNode {
    graph
        .nodes_slice()
        .iter()
        .find(|n| n.istopnode)
        .unwrap_or(&graph.root)
}

/// Why `graph` cannot be offered as a branch, if it cannot: every check a
/// graft would otherwise carry over unmade (alizarin copies a branch's inside
/// as it is).
fn inside_problems(graph: &StaticGraph, ontology: &Ontology) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if graph.isresource == Some(true) {
        out.push("it is a resource model, not a branch (isresource is true)".into());
    }
    if graph
        .publication
        .as_ref()
        .and_then(|p| p.get("publicationid"))
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        out.push("it is not published (no publication.publicationid)".into());
    }
    let nodes = graph.nodes_slice();
    let root = root_of(graph);
    if !nodes.iter().any(|n| n.nodeid == root.nodeid) {
        out.push("its root is not among its nodes".into());
    }
    let root_group = root
        .nodegroup_id
        .clone()
        .unwrap_or_else(|| root.nodeid.clone());
    match graph.nodegroups_slice().iter().find(|g| g.nodegroupid == root_group).map(|g| g.cardinality.as_deref()) {
        Some(Some("1")) | Some(Some("n")) => {}
        Some(_) => out.push("its root field group states no cardinality (\"1\" or \"n\"): whether a record may hold several must be decided before it is published".into()),
        None => out.push("it has no field group for its root, so a graft would leave the root's fields in no group".into()),
    }
    let mut aliases: HashSet<&str> = HashSet::new();
    let mut ids: HashSet<&str> = HashSet::new();
    for n in nodes {
        let called = n.alias.as_deref().filter(|a| !a.trim().is_empty());
        let shown = called.unwrap_or(&n.nodeid);
        if !ids.insert(&n.nodeid) {
            out.push(format!("node id {} is in it twice", n.nodeid));
        }
        match called {
            None => out.push(format!("node {} has no alias", n.nodeid)),
            Some(a) if !aliases.insert(a) => out.push(format!("alias '{a}' is in it twice")),
            Some(_) => {}
        }
        let classes = classes_of(n);
        if classes.is_empty() {
            out.push(format!("node '{shown}' has no ontology class"));
        }
        for c in classes.iter().filter(|c| !ontology.has_class(c)) {
            out.push(format!("node '{shown}': the ontology has no class '{c}'"));
        }
        if n.nodeid != root.nodeid {
            let into = graph
                .edges_slice()
                .iter()
                .filter(|e| e.rangenode_id == n.nodeid)
                .count();
            if into != 1 {
                out.push(format!(
                    "node '{shown}' has {into} edges into it (a branch is a tree: exactly one)"
                ));
            }
            if n.nodegroup_id
                .as_ref()
                .is_none_or(|g| !graph.nodegroups_slice().iter().any(|x| x.nodegroupid == *g))
            {
                out.push(format!("node '{shown}' is in no field group of the branch"));
            }
        }
    }
    let node = |id: &str| nodes.iter().find(|n| n.nodeid == id);
    for e in graph.edges_slice() {
        let (Some(from), Some(to)) = (node(&e.domainnode_id), node(&e.rangenode_id)) else {
            out.push(format!(
                "edge {} joins a node the branch does not have",
                e.edgeid
            ));
            continue;
        };
        let (a, b) = (
            from.alias.as_deref().unwrap_or(&from.nodeid),
            to.alias.as_deref().unwrap_or(&to.nodeid),
        );
        let property = e.ontologyproperty.as_deref().unwrap_or("");
        if let Err(why) = ontology.check(&classes_of(from), property, &classes_of(to)) {
            out.push(format!("edge '{a}' -> '{b}': {why}"));
        }
    }
    out
}

impl Library {
    /// Read and check every `*.json` of `dir` (a file whose name starts with
    /// `_` is skipped, as for model graphs). `models`: `(graph id, name)` of
    /// the models the server holds; a branch of one of those ids is not
    /// offered.
    pub fn load(
        dir: &Path,
        ontology: Rc<Ontology>,
        models: &[(String, String)],
    ) -> Result<Library, String> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .map_err(|e| format!("reading the branch library {}: {e}", dir.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|f| {
                f.extension().is_some_and(|x| x == "json")
                    && !f
                        .file_stem()
                        .is_some_and(|s| s.to_string_lossy().starts_with('_'))
            })
            .collect();
        files.sort();
        let mut branches: Vec<Branch> = Vec::new();
        let mut rejected: Vec<Rejected> = Vec::new();
        for file in files {
            let shown = file
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default();
            let mut reject = |name: Option<String>, graph_id: Option<String>, why: String| {
                rejected.push(Rejected {
                    file: shown.clone(),
                    name,
                    graph_id,
                    why,
                })
            };
            let bytes = match std::fs::read(&file) {
                Ok(b) => b,
                Err(e) => {
                    reject(None, None, format!("it cannot be read: {e}"));
                    continue;
                }
            };
            let raw: Value = match serde_json::from_slice(&bytes) {
                Ok(v) => v,
                Err(e) => {
                    reject(None, None, format!("it is not JSON: {e}"));
                    continue;
                }
            };
            let doc = match raw.get("graph").and_then(Value::as_array) {
                Some(list) if list.len() == 1 => list[0].clone(),
                Some(list) => {
                    reject(None, None, format!("it holds {} graphs: a library file is one branch (its content hash is what a graft records)", list.len()));
                    continue;
                }
                None => raw,
            };
            let mut graph: StaticGraph = match serde_json::from_value(doc) {
                Ok(g) => g,
                Err(e) => {
                    reject(None, None, format!("it is not a graph: {e}"));
                    continue;
                }
            };
            graph.build_indices();
            let name = ros_madair_query::graph_name_in(&graph, &[]);
            let graph_id = graph.graph_id().to_string();
            let problems = inside_problems(&graph, &ontology);
            if !problems.is_empty() {
                let more = problems.len().saturating_sub(PROBLEMS_NAMED);
                let mut why = problems
                    .into_iter()
                    .take(PROBLEMS_NAMED)
                    .collect::<Vec<_>>()
                    .join("; ");
                if more > 0 {
                    why.push_str(&format!("; and {more} more"));
                }
                reject(Some(name), Some(graph_id), why);
                continue;
            }
            if let Some((_, model)) = models.iter().find(|(id, _)| *id == graph_id) {
                reject(Some(name), Some(graph_id), format!("its graph id is the id of the model '{model}' (alizarin derives a graph id from the name alone: publish the branch under another name, or with an explicit graph id)"));
                continue;
            }
            let root = root_of(&graph);
            let root_group = root
                .nodegroup_id
                .clone()
                .unwrap_or_else(|| root.nodeid.clone());
            branches.push(Branch {
                root_classes: classes_of(root),
                many: graph
                    .nodegroups_slice()
                    .iter()
                    .any(|g| g.nodegroupid == root_group && g.cardinality.as_deref() == Some("n")),
                publication: graph
                    .publication
                    .as_ref()
                    .and_then(|p| p.get("publicationid"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                sha256: sha256_hex(&bytes),
                name,
                graph_id,
                file,
                graph,
            });
        }
        // Two entries of one graph id (or of one name): neither is offered,
        // so which one a graft means never depends on file order.
        let twice = |key: &dyn Fn(&Branch) -> String| -> HashSet<String> {
            let mut seen: BTreeMap<String, usize> = BTreeMap::new();
            for b in &branches {
                *seen.entry(key(b)).or_default() += 1;
            }
            seen.into_iter()
                .filter(|(_, n)| *n > 1)
                .map(|(k, _)| k)
                .collect()
        };
        let same_id = twice(&|b| b.graph_id.clone());
        let same_name = twice(&|b| b.name.to_lowercase());
        let file_of = |b: &Branch| {
            b.file
                .file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default()
        };
        let mut kept = Vec::new();
        for b in std::mem::take(&mut branches) {
            let clash = if same_id.contains(&b.graph_id) {
                Some(format!("another library entry has the same graph id {} (alizarin derives a graph id from the name alone)", b.graph_id))
            } else if same_name.contains(&b.name.to_lowercase()) {
                Some(format!("another library entry is also named '{}'", b.name))
            } else {
                None
            };
            match clash {
                Some(why) => rejected.push(Rejected {
                    file: file_of(&b),
                    name: Some(b.name.clone()),
                    graph_id: Some(b.graph_id.clone()),
                    why,
                }),
                None => kept.push(b),
            }
        }
        rejected.sort_by(|a, b| a.file.cmp(&b.file));
        Ok(Library {
            dir: dir.to_path_buf(),
            ontology,
            branches: kept,
            rejected,
            base: BaseCheck::default(),
        })
    }

    /// A branch on offer, by name (case does not matter) or graph id.
    pub fn find(&self, said: &str) -> Option<&Branch> {
        let said = said.trim();
        self.branches
            .iter()
            .find(|b| b.graph_id == said || b.name.eq_ignore_ascii_case(said))
    }

    fn names(&self) -> String {
        if self.branches.is_empty() {
            "none".into()
        } else {
            self.branches
                .iter()
                .map(|b| b.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        }
    }

    /// The `branches` block of `overview`. `fields`: list each branch's
    /// fields (the `--memory-fields` switch); without it, names only.
    pub fn overview_json(&self, fields: bool) -> Value {
        let mut out = Map::new();
        if !self.base.agrees() {
            // Nothing is on offer, so no branch is listed as if it were.
            out.insert("grafting".into(), json!(format!("NOT OFFERED: the models this server reads disagree with the ontology it was given (--ontology), so that ontology is not taken to be the one the base was built against, and nothing is grafted on the strength of it. The operator must supply the ontology the base was built against. \"first\": what disagrees (the first {DISAGREEMENTS_NAMED} kinds, most frequent first) and where it was first met.")));
            out.insert("base_ontology".into(), self.base.overview_json());
            return Value::Object(out);
        }
        out.insert("base_ontology".into(), self.base.overview_json());
        if fields {
            out.insert("how_to_read".into(), json!("branches `graft` can add to a model, when what you learn fits no field it has. Per branch: its root class (the range the attaching \"property\" must have), whether a record holds one or several, and its fields as NAME TYPE [Class via property] (types as in \"fields\"; `+`: several; `group{…}`: fields of one entry). Classes and properties are shown by their last segment."));
            let offered: Vec<Value> = self
                .branches
                .iter()
                .map(|b| json!({"name": b.name, "root_class": b.root_classes, "holds": if b.many { "several per record" } else { "one per record" }, "fields": branch_fields(&b.graph)}))
                .collect();
            out.insert("offered".into(), json!(offered));
        } else {
            out.insert(
                "offered".into(),
                json!(self
                    .branches
                    .iter()
                    .map(|b| b.name.as_str())
                    .collect::<Vec<_>>()),
            );
            out.insert("note".into(), json!("names only (the field list is off); `graft` with \"dry_run\": true says what a branch would add"));
        }
        if !self.rejected.is_empty() {
            let list: Vec<Value> = self
                .rejected
                .iter()
                .map(|r| {
                    let mut o = json!({"file": r.file, "why": r.why});
                    if let Some(n) = &r.name {
                        o["name"] = json!(n);
                    }
                    o
                })
                .collect();
            out.insert("not_offered".into(), json!(list));
        }
        Value::Object(out)
    }
}

pub(crate) fn short_type(datatype: &str) -> &str {
    match datatype {
        "string" => "text",
        "boolean" => "bool",
        "edtf" => "date",
        "concept" => "term",
        "concept-list" | "reference" => "terms",
        "resource-instance" => "link",
        "resource-instance-list" => "links",
        "geojson-feature-collection" => "geo",
        other => other,
    }
}

/// A branch's fields on one line: `NAME TYPE [Class via property]`.
fn branch_fields(graph: &StaticGraph) -> String {
    let root = root_of(graph);
    fn walk(graph: &StaticGraph, parent: &str) -> Vec<String> {
        let mut children: Vec<(&StaticNode, Option<&str>)> = graph
            .edges_slice()
            .iter()
            .filter(|e| e.domainnode_id == parent)
            .filter_map(|e| {
                graph
                    .nodes_slice()
                    .iter()
                    .find(|n| n.nodeid == e.rangenode_id)
                    .map(|n| (n, e.ontologyproperty.as_deref()))
            })
            .collect();
        children.sort_by_key(|(n, _)| (n.sortorder.unwrap_or(0), n.alias.clone()));
        children
            .into_iter()
            .map(|(n, property)| {
                let alias = n.alias.as_deref().unwrap_or(&n.nodeid);
                // Its own field group, holding several.
                let many = n.nodegroup_id.as_deref() == Some(n.nodeid.as_str())
                    && graph.nodegroups_slice().iter().any(|g| {
                        g.nodegroupid == n.nodeid && g.cardinality.as_deref() == Some("n")
                    });
                let plus = if many { "+" } else { "" };
                let typed = format!(
                    "[{} via {}]",
                    shorts(&classes_of(n)),
                    property.map(short).unwrap_or("?")
                );
                if n.datatype == "semantic" {
                    format!(
                        "{alias}{plus}{{{}}} {typed}",
                        walk(graph, &n.nodeid).join("; ")
                    )
                } else {
                    format!("{alias} {}{plus} {typed}", short_type(&n.datatype))
                }
            })
            .collect()
    }
    walk(graph, &root.nodeid).join("; ")
}

/// What [`plan`] decided.
pub enum Planned {
    /// The model graph already carries this branch at this node by this
    /// property: nothing to do.
    Present,
    /// The grafted model graph.
    Apply(Box<StaticGraph>),
}

pub(crate) fn alias_or_id(node: &StaticNode) -> &str {
    node.alias
        .as_deref()
        .filter(|a| !a.is_empty())
        .unwrap_or(&node.nodeid)
}

/// A refusal, in the reader's words, for the first link field of `nodes`
/// that points at a model whose class is not the field's class or beneath it.
///
/// It is alizarin's rule (from 2.0.0-alpha.156), which alizarin words with the
/// model's graph id; here the models are named, each with its class, and so
/// are the models the field COULD point at. As alizarin does, a field or a
/// model with no class is passed. A model the tier withholds, or one these
/// layers do not have, is left to the caller and to alizarin: it is not named.
pub(crate) fn link_class_refusal<'a>(
    ontology: &Ontology,
    s: &Session,
    nodes: impl IntoIterator<Item = &'a StaticNode>,
) -> Option<String> {
    nodes
        .into_iter()
        .filter(|n| {
            matches!(
                n.datatype.as_str(),
                "resource-instance" | "resource-instance-list"
            )
        })
        .find_map(|n| {
            link_class_refusal_of(
                ontology,
                s,
                alias_or_id(n),
                &classes_of(n),
                &ros_madair_handlers::ontology::link_declared_targets(n),
            )
        })
}

/// Class names as a reader is told them: short, with spaces (`E53 Place`).
fn classes_said(classes: &[String]) -> String {
    shorts(classes).replace('_', " ")
}

/// Whether model `i` is of one of `classes` or beneath it, as alizarin judges a
/// link's target (a model with no class is passed).
fn target_fits(ontology: &Ontology, s: &Session, i: usize, classes: &[String]) -> bool {
    let validator = ontology.validator();
    let roots = classes_of(s.models[i].graph.get_root());
    roots.is_empty()
        || roots.iter().any(|root| {
            classes
                .iter()
                .any(|class| validator.is_class_or_beneath(root, class))
        })
}

/// Whether a link among `nodes` points at a model the tier WITHHOLDS that is
/// not of the link's class. alizarin would refuse it naming the model's graph
/// id; the caller refuses first, naming nothing ([`link_class_refusal`] looks
/// at readable models only).
pub(crate) fn withheld_link_misfit<'a>(
    ontology: &Ontology,
    s: &Session,
    nodes: impl IntoIterator<Item = &'a StaticNode>,
) -> bool {
    nodes
        .into_iter()
        .filter(|n| {
            matches!(
                n.datatype.as_str(),
                "resource-instance" | "resource-instance-list"
            )
        })
        .any(|n| {
            let classes = classes_of(n);
            !classes.is_empty()
                && ros_madair_handlers::ontology::link_declared_targets(n)
                    .into_iter()
                    .filter_map(|id| s.model_index(id))
                    .any(|i| s.denied_model(i).is_some() && !target_fits(ontology, s, i, &classes))
        })
}

/// [`link_class_refusal`] for one link field, by its alias, classes and the
/// graph ids of the models it points at.
pub(crate) fn link_class_refusal_of(
    ontology: &Ontology,
    s: &Session,
    alias: &str,
    classes: &[String],
    targets: &[&str],
) -> Option<String> {
    if classes.is_empty() {
        return None;
    }
    let fits = |i: usize| target_fits(ontology, s, i, classes);
    let readable = |i: &usize| s.denied_model(*i).is_none();
    let wrong: Vec<String> = targets
        .iter()
        .filter_map(|id| s.model_index(id))
        .filter(readable)
        .filter(|i| !fits(*i))
        .map(|i| {
            format!(
                "{} ({})",
                s.models[i].name,
                classes_said(&classes_of(s.models[i].graph.get_root()))
            )
        })
        .collect();
    if wrong.is_empty() {
        return None;
    }
    let could: Vec<&str> = (0..s.models.len())
        .filter(readable)
        .filter(|i| fits(*i))
        .map(|i| s.models[i].name.as_str())
        .collect();
    Some(format!(
        "link '{alias}' is classed {}, so the records it points at must be of that class or one beneath it. Not so: {}. Models it could point at: {}",
        classes_said(classes),
        wrong.join(", "),
        if could.is_empty() { "none".to_string() } else { could.join(", ") }
    ))
}

/// Decide one graft of `branch` into `host` at node `at` by `property`: the
/// one statement of what is refused, for the tool and for replay.
///
/// The ids a graft gives are learnt by RUNNING alizarin's graft, not by
/// copying its derivation: the grafted nodes are the ones it appends, in the
/// branch's node order.
pub fn plan(
    ontology: &Ontology,
    targets: &Targets,
    host: &StaticGraph,
    model: &str,
    branch: &Branch,
    at: &str,
    property: &str,
) -> Result<Planned, String> {
    let name = &branch.name;
    let at_node = host
        .nodes_slice()
        .iter()
        .find(|n| n.nodeid == at)
        .ok_or_else(|| format!("model {model} has no node {at} to attach branch {name} to"))?;
    let at_said = alias_or_id(at_node).to_string();
    let host_classes = classes_of(at_node);
    // A replay is not checked against the ontology: see [`Targets`].
    let checked = targets.strict();
    if checked && host_classes.is_empty() {
        return Err(format!(
            "'{at_said}' of model {model} has no ontology class, so no property from it to branch {name} can be checked against the ontology, and nothing unchecked is grafted"
        ));
    }
    let property = property.trim();
    if property.is_empty() {
        return Err(format!(
            "\"property\" is required: the ontology property that runs from '{at_said}' of {model} ({}) to the root of branch {name} ({}). {}",
            shorts(&host_classes),
            shorts(&branch.root_classes),
            ontology.valid_said(&host_classes, &branch.root_classes)
        ));
    }
    if let Some(why) = checked
        .then(|| {
            ontology
                .check(&host_classes, property, &branch.root_classes)
                .err()
        })
        .flatten()
    {
        // The declared domain and range, where the ontology has the property.
        let declared = if ontology.declared(property).is_some() {
            format!("{}; here", ontology.declared_said(property))
        } else {
            "Here".to_string()
        };
        return Err(format!(
            "{why}. {declared} it would run from '{at_said}' of {model} ({}) to the root of branch {name} ({}). {}",
            shorts(&host_classes),
            shorts(&branch.root_classes),
            ontology.valid_said(&host_classes, &branch.root_classes)
        ));
    }
    let branch_nodes = branch.graph.nodes_slice();
    let branch_root = root_of(&branch.graph);
    let host_nodes = host.nodes_slice();
    let node_of = |id: &str| host_nodes.iter().find(|n| n.nodeid == id);
    let said_of = |id: &str| node_of(id).map(alias_or_id).unwrap_or(id).to_string();
    // Where a node comes into the host: (the node above it, the property).
    let into = |id: &str| -> Vec<(&str, Option<&str>)> {
        host.edges_slice()
            .iter()
            .filter(|e| e.rangenode_id == id)
            .map(|e| (e.domainnode_id.as_str(), e.ontologyproperty.as_deref()))
            .collect()
    };
    // The ids this graft gives: the host's graph id, the branch node and the
    // attach node, no suffix. So an earlier graft HERE is known by its ids.
    let id_here = |n: &StaticNode| {
        grafted_id(
            &host.graphid,
            GraftedItem::Node,
            &n.nodeid,
            &at_node.nodeid,
            None,
        )
    };
    let new_root = id_here(branch_root);
    let here: Vec<&StaticNode> = branch_nodes
        .iter()
        .filter_map(|n| node_of(&id_here(n)))
        .collect();
    if !here.is_empty() {
        if here.len() != branch_nodes.len() {
            return Err(format!(
                "model {model} already holds {} of the {} nodes a graft of branch {name} at '{at_said}' would add, and not as a whole graft of this branch. The model graph must be repaired first",
                here.len(),
                branch_nodes.len()
            ));
        }
        if let Some(other) = here
            .iter()
            .find(|n| n.sourcebranchpublication_id.as_deref() != Some(branch.publication.as_str()))
        {
            return Err(format!(
                "ANOTHER VERSION of branch {name} is already grafted at '{at_said}' of model {model} (its origin mark there is {}; the library's publication is {}): the two would share field ids and disagree on what they are",
                other.sourcebranchpublication_id.as_deref().unwrap_or("none"),
                branch.publication
            ));
        }
        return match into(&new_root).as_slice() {
            [(node, by)] if *node == at_node.nodeid && *by == Some(property) => Ok(Planned::Present),
            [(node, by)] if *node == at_node.nodeid => Err(format!(
                "branch {name} is already in model {model}, attached at '{at_said}' by {}. The same branch cannot also be attached at '{at_said}' by {property}: one graft has one property. Write to the fields it already has",
                by.unwrap_or("no property")
            )),
            _ => Err(format!("model {model} holds the nodes of branch {name} for '{at_said}' but not its one edge from '{at_said}'. The model graph must be repaired first")),
        };
    }
    // The branch somewhere else in the model. alizarin gives a graft at
    // another node other ids, so it would accept this; the copies would be
    // separate fields under the same names, and this server grafts a branch
    // into a model once. Known by the origin mark of this version, or by the
    // branch's graph id on the grafted root's field group (any version).
    let elsewhere: Option<&StaticNode> = host
        .nodegroups_slice()
        .iter()
        .find(|g| g.sourcebranch_graph_id.as_deref() == Some(branch.graph_id.as_str()))
        .and_then(|g| node_of(&g.nodegroupid))
        .or_else(|| {
            host_nodes.iter().find(|n| {
                n.sourcebranchpublication_id.as_deref() == Some(branch.publication.as_str())
            })
        });
    if let Some(found) = elsewhere {
        // Up to the graft's root: the first node whose parent is not of the branch.
        let marked = |id: &str| {
            node_of(id).is_some_and(|n| {
                n.sourcebranchpublication_id.is_some()
                    && n.sourcebranchpublication_id == found.sourcebranchpublication_id
            })
        };
        let (mut root, mut steps) = (found.nodeid.as_str(), 0);
        let (there, by) = loop {
            match into(root).as_slice() {
                [(above, _)] if marked(above) && steps < host_nodes.len() => {
                    root = above;
                    steps += 1;
                }
                [(above, by)] => break (said_of(above), by.unwrap_or("no property").to_string()),
                _ => break ("an unknown node".to_string(), "no property".to_string()),
            }
        };
        return Err(format!(
            "branch {name} is already in model {model}, attached at '{there}' by {by}. The same branch cannot also be attached at '{at_said}' by {property}: the second copy would be separate fields under the same names, and a branch is grafted into a model once. Write to the fields it already has"
        ));
    }
    // No rename: a field must be called in every layer what the branch calls it.
    let taken: HashSet<&str> = host_nodes
        .iter()
        .filter_map(|n| n.alias.as_deref())
        .collect();
    let mut clashes: Vec<&str> = branch_nodes
        .iter()
        .filter_map(|n| n.alias.as_deref())
        .filter(|a| taken.contains(a))
        .collect();
    clashes.sort_unstable();
    if !clashes.is_empty() {
        return Err(format!(
            "branch {name} names {} '{}', and model {model} already has {} of that name. A branch is grafted under its own names (renamed to '{}_n1', no other layer's graft of this branch would match it), so this graft is refused",
            if clashes.len() == 1 { "a field" } else { "fields" },
            clashes.join("', '"),
            if clashes.len() == 1 { "a node" } else { "nodes" },
            clashes[0]
        ));
    }
    // alizarin makes the graft and is the check that counts: the attaching
    // edge and the branch's inside against the ontology, nothing unclassed,
    // no second copy here, no renamed alias.
    let before = host_nodes.len();
    let mutation = GraphMutation::AddSubgraph(AddSubgraphParams {
        subgraph: branch.graph.clone(),
        target_node_id: at_node.nodeid.clone(),
        ontology_property: property.to_string(),
        alias_suffix: None,
        alias_prefix: None,
        name_prefix: None,
    });
    let (target_graphs, target_concepts) = targets.given();
    let options = MutatorOptions {
        autocreate_card: false,
        autocreate_widget: false,
        ontology_validator: targets.validator(ontology),
        strict_ontology: targets.strict(),
        alias_clash: AliasClash::Refuse,
        skip_publication: true,
        target_graphs,
        target_concepts,
        ..Default::default()
    };
    let mut grafted = apply_mutations(host, vec![mutation], options)
        .map_err(|e| format!("alizarin refused the graft of branch {name} into {model}: {e}"))?;
    grafted.build_indices();
    let added = &grafted.nodes_slice()[before..];
    if added.len() != branch_nodes.len() || !added.iter().any(|n| n.nodeid == new_root) {
        return Err(format!(
            "alizarin added {} nodes for the {} of branch {name}, {} the root id this server computed for it: not grafted",
            added.len(),
            branch_nodes.len(),
            if added.iter().any(|n| n.nodeid == new_root) { "with" } else { "without" }
        ));
    }
    Ok(Planned::Apply(Box::new(grafted)))
}

/// The `graft` tool's arguments.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraftRequest {
    /// The branch, by name or graph id.
    pub branch: String,
    /// The host model, by name, slug or graph id.
    pub into: String,
    /// The alias of the node to attach to; the model itself when absent.
    #[serde(default)]
    pub at: Option<String>,
    /// The ontology property from that node to the branch's root.
    #[serde(default)]
    pub property: Option<String>,
    /// Why the model needs the branch, in a sentence.
    #[serde(default)]
    pub because: Option<String>,
    #[serde(default)]
    pub dry_run: bool,
}

/// A graft or an extension another layer of the stack made, as its journal
/// (lying beside the layer) says. Unsigned evidence: used to refuse and to
/// report, never to change what is read.
#[derive(Debug, Clone)]
pub struct LayerChange {
    pub layer: usize,
    pub change: SchemaChange,
}

pub(crate) const NOT_WRITTEN: &str = "Nothing was written";

impl Session {
    /// Take `ontology` as the one the base was built against, and check the
    /// base's own models against it ([`check_base`]). Before the memory is
    /// attached: the memory journal's grafts and extensions are replayed
    /// against it. A server given `--ontology` and no `--branches` has this
    /// and no library: `extend` is offered, `graft` is not.
    pub fn attach_ontology(&mut self, ontology: Ontology) -> Result<&Checked, String> {
        if self.memory.is_some() {
            return Err("the ontology must be attached before the memory directory (its journal's grafts and extensions are replayed against it)".into());
        }
        if self.branches.is_some() {
            return Err("the ontology must be attached before the branch library (its branches were checked against the ontology it was attached with)".into());
        }
        let base: Vec<(&str, &StaticGraph, bool)> = self
            .models
            .iter()
            .enumerate()
            .map(|(m, x)| (x.name.as_str(), &x.graph, self.denied_model(m).is_some()))
            .collect();
        let base = check_base(&ontology, &base, self.reader.excluded_nodegroups());
        self.ontology = Some(Checked {
            ontology: Rc::new(ontology),
            base,
        });
        Ok(self.ontology.as_ref().unwrap())
    }

    /// [`attach_ontology`](Self::attach_ontology) from RDFS/XML files, base first.
    pub fn attach_ontology_files(&mut self, files: &[PathBuf]) -> Result<&Checked, String> {
        if files.is_empty() {
            return Err("no ontology file was given (--ontology <rdfs file>)".into());
        }
        self.attach_ontology(Ontology::load(files)?)
    }

    /// Attach the branch library at `dir`, checked against the session's
    /// ontology; where none is attached yet, the one in `ontology` (RDFS/XML
    /// files, base first) is attached first. Before the memory is attached:
    /// the memory's journal is replayed against it. Returns the library (its
    /// rejected entries are also in `overview`).
    ///
    /// The base's own models are checked against the ontology when it is
    /// attached ([`check_base`]); where they disagree the library is still
    /// attached (a journal's grafts are replayed against it, each checked as
    /// it was when made) and nothing new is grafted.
    pub fn attach_branches(
        &mut self,
        dir: &Path,
        ontology: &[PathBuf],
    ) -> Result<&Library, String> {
        if self.memory.is_some() {
            return Err("the branch library must be attached before the memory directory (its journal's grafts are replayed against the library)".into());
        }
        if self.ontology.is_none() {
            if ontology.is_empty() {
                return Err("a branch library needs the base's ontology (--ontology <rdfs file>): a branch is offered only once every class and property in it has been checked, and a graft only when its attaching property has".into());
            }
            self.attach_ontology(Ontology::load(ontology)?)?;
        }
        let checked = self.ontology.as_ref().unwrap();
        let models: Vec<(String, String)> = self
            .models
            .iter()
            .map(|m| (m.graph_id.clone(), m.name.clone()))
            .collect();
        let mut library = Library::load(dir, checked.ontology.clone(), &models)?;
        library.base = checked.base.clone();
        self.branches = Some(library);
        Ok(self.branches.as_ref().unwrap())
    }

    /// Whether `graft` is offered: a library is attached and the base's own
    /// models agree with the ontology it was checked against.
    pub fn grafting_offered(&self) -> bool {
        self.branches.as_ref().is_some_and(|l| l.base.agrees())
    }

    /// Whether `extend` is offered: the server has the ontology and the
    /// base's own models agree with it. No branch library is needed.
    pub fn extending_offered(&self) -> bool {
        self.ontology.as_ref().is_some_and(|c| c.base.agrees())
    }

    /// Put `graph` in place of model `m`'s graph and describe the model
    /// afresh. The caller reinstalls the reader (text flags, scopes).
    pub(crate) fn replace_model(&mut self, m: usize, graph: StaticGraph) -> Model {
        let records = self.models[m].records;
        let new = Model::from_graph(graph, &self.registry, records, &self.languages);
        std::mem::replace(&mut self.models[m], new)
    }

    /// Replay the memory journal's grafts and extensions over the handed
    /// model graphs, in journal order (an extension may sit under a grafted
    /// group, and a branch under an extended one). An error is the reason
    /// the memory cannot be attached: a layer whose facts sit under added
    /// fields must not be opened without them.
    pub(crate) fn replay_schema(&mut self, changes: &[SchemaChange]) -> Result<(), String> {
        // All or nothing: a session whose memory was not attached reads the
        // model graphs it was handed.
        let mut undo: Vec<(usize, Model)> = Vec::new();
        let done = self.replay_onto(changes, &mut undo);
        if done.is_err() {
            for (m, old) in undo.into_iter().rev() {
                self.models[m] = old;
            }
        } else if !changes.is_empty() {
            self.models_changed();
        }
        done
    }

    fn replay_onto(
        &mut self,
        changes: &[SchemaChange],
        undo: &mut Vec<(usize, Model)>,
    ) -> Result<(), String> {
        let (mut grafts, mut extensions) = (0, 0);
        for change in changes {
            let (m, graph) = match change {
                SchemaChange::Graft(g) => {
                    grafts += 1;
                    self.replay_graft(grafts, g)?
                }
                SchemaChange::Extend(x) => {
                    extensions += 1;
                    self.replay_extension(extensions, x)?
                }
            };
            if let Some(graph) = graph {
                let old = self.replace_model(m, *graph);
                undo.push((m, old));
            }
        }
        Ok(())
    }

    /// One graft of the journal, the `n`th: the model it is into, and the
    /// grafted graph (`None` when the model already carries it).
    fn replay_graft(
        &self,
        n: usize,
        g: &Graft,
    ) -> Result<(usize, Option<Box<StaticGraph>>), String> {
        let said = format!(
            "the memory journal's graft {} (branch {} into model {}, {})",
            n,
            g.branch,
            self.model_index(&g.graph_id)
                .map(|m| self.models[m].name.clone())
                .unwrap_or_else(|| g.graph_id.clone()),
            crate::memory::iso_utc(g.at)
        );
        let fail = |why: String| {
            format!("{said} cannot be replayed: {why}. The layer's facts under the grafted fields cannot be read without it, so the memory is not attached")
        };
        let Some(library) = &self.branches else {
            return Err(fail(
                "this server was started without a branch library (--branches, with --ontology)"
                    .into(),
            ));
        };
        let Some(branch) = library
            .branches
            .iter()
            .find(|b| b.graph_id == g.branch_graph_id)
        else {
            return Err(fail(
                match library
                    .rejected
                    .iter()
                    .find(|r| r.graph_id.as_deref() == Some(g.branch_graph_id.as_str()))
                {
                    Some(r) => format!(
                        "the library at {} holds the branch ({}) but does not offer it: {}",
                        library.dir.display(),
                        r.file,
                        r.why
                    ),
                    None => format!(
                        "the library at {} has no branch with graph id {}",
                        library.dir.display(),
                        g.branch_graph_id
                    ),
                },
            ));
        };
        if branch.sha256 != g.sha256 {
            return Err(fail(format!(
                "the branch file {} has changed since it was grafted (its SHA-256 was {} and is now {}); a published branch must not change under a graft made from it",
                branch.file.display(),
                g.sha256,
                branch.sha256
            )));
        }
        if branch.publication != g.publication {
            return Err(fail(format!(
                "the branch's publication id was {} and is now {}",
                g.publication, branch.publication
            )));
        }
        let Some(m) = self.model_index(&g.graph_id) else {
            return Err(fail(format!(
                "this server was given no model graph {}",
                g.graph_id
            )));
        };
        if let Some(denied) = self.denied_model(m) {
            return Err(fail(denied));
        }
        match plan(
            &library.ontology,
            &Targets::as_made(),
            &self.models[m].graph,
            &self.models[m].name,
            branch,
            &g.at_node,
            &g.property,
        )
        .map_err(fail)?
        {
            Planned::Present => Ok((m, None)),
            Planned::Apply(graph) => Ok((m, Some(graph))),
        }
    }

    /// The grafts and extensions the OTHER layers of the stack made, by their
    /// journals, in journal order per layer: a layer given with `--layer` that
    /// is a generation of a memory directory has its journal beside it. Each
    /// journal is read once.
    pub fn layer_schema(&self) -> &[LayerChange] {
        self.layer_schema.get_or_init(|| {
            let mut out = Vec::new();
            for (layer, dir) in self.base_layer_dirs().iter().enumerate() {
                let Some(parent) = dir.parent().filter(|p| p.join("layer.json").is_file()) else {
                    continue;
                };
                match crate::memory::journal_schema(&parent.join("journal.jsonl")) {
                    Ok(list) => out.extend(list.into_iter().map(|change| LayerChange { layer, change })),
                    Err(e) => eprintln!("ros-madair-mcp: layer {layer}: its journal's grafts and extensions cannot be read ({e})"),
                }
            }
            out
        })
    }

    /// The grafts among [`layer_schema`](Self::layer_schema), each with its layer.
    pub fn layer_grafts(&self) -> impl Iterator<Item = (usize, &Graft)> {
        self.layer_schema().iter().filter_map(|c| match &c.change {
            SchemaChange::Graft(g) => Some((c.layer, g)),
            SchemaChange::Extend(_) => None,
        })
    }

    /// The extensions among [`layer_schema`](Self::layer_schema), each with its layer.
    pub fn layer_extensions(&self) -> impl Iterator<Item = (usize, &crate::memory::Extend)> {
        self.layer_schema().iter().filter_map(|c| match &c.change {
            SchemaChange::Extend(x) => Some((c.layer, x)),
            SchemaChange::Graft(_) => None,
        })
    }

    /// What this reader lacks of the schema its layers were written under,
    /// for `overview`: per layer, the grafts its journal names with whether
    /// the model graphs in use carry them, and the count of its remembered
    /// values under field groups no model graph in use has. `None` when there
    /// is nothing to say.
    ///
    /// The tier: a graft into a model the caller may not read is not listed,
    /// and the count is of records the caller reads only (a fact of a
    /// withheld field group is dropped by the reader before it is counted).
    pub fn schema_gaps(&self) -> Option<Value> {
        let mut per_layer: BTreeMap<usize, Map<String, Value>> = BTreeMap::new();
        for (layer, g) in self.layer_grafts() {
            let Some(m) = self.model_index(&g.graph_id) else {
                per_layer
                    .entry(layer)
                    .or_default()
                    .entry("grafts")
                    .or_insert_with(|| json!([]))
                    .as_array_mut()
                    .unwrap()
                    .push(json!({
                        "branch": g.branch, "into": g.graph_id, "in_use": false,
                        "note": "this server was given no graph for that model",
                    }));
                continue;
            };
            if self.denied_model(m).is_some() {
                continue;
            }
            let model = &self.models[m];
            let carried =
                model.graph.nodes_slice().iter().any(|n| {
                    n.sourcebranchpublication_id.as_deref() == Some(g.publication.as_str())
                });
            let mut o = json!({"branch": g.branch, "into": model.name, "at": g.at_alias.clone().unwrap_or_else(|| g.at_node.clone()), "property": g.property, "in_use": carried});
            if !carried {
                o["note"] = json!("the model graph this server reads does not carry this branch: the fields it adds are unknown here, and values the layer holds under them are not shown");
            }
            per_layer
                .entry(layer)
                .or_default()
                .entry("grafts")
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .unwrap()
                .push(o);
        }
        // The single nodes a layer added (`extend`), likewise.
        for (layer, x) in self.layer_extensions() {
            let Some(m) = self
                .model_index(&x.graph_id)
                .filter(|m| self.denied_model(*m).is_none())
            else {
                continue;
            };
            let model = &self.models[m];
            let carried = model
                .graph
                .nodes_slice()
                .iter()
                .any(|n| n.nodeid == x.node_id);
            let mut o = json!({"field": x.alias, "into": model.name, "at": x.at_alias.clone().unwrap_or_else(|| x.at_node.clone()), "class": x.class, "property": x.property, "in_use": carried});
            if !carried {
                o["note"] = json!("the model graph this server reads does not carry this field, and values the layer holds under it are not shown. `extend` with the same alias, parent, class, property and type adds it here");
            }
            per_layer
                .entry(layer)
                .or_default()
                .entry("extensions")
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .unwrap()
                .push(o);
        }
        for (layer, (facts, groups)) in self.stack.unknown_groups() {
            let o = per_layer.entry(*layer).or_default();
            o.insert("values_not_shown".into(), json!(facts));
            o.insert("unknown_field_groups".into(), json!(groups.len()));
        }
        // Only what is missing is worth a line in every overview.
        let list: Vec<Value> = per_layer
            .into_iter()
            .filter(|(_, o)| {
                o.contains_key("values_not_shown")
                    || ["grafts", "extensions"].iter().any(|k| {
                        o.get(*k)
                            .and_then(Value::as_array)
                            .is_some_and(|a| a.iter().any(|g| g["in_use"] == false))
                    })
            })
            .map(|(layer, mut o)| {
                o.insert("layer".into(), json!(self.layer_label(layer)));
                Value::Object(o)
            })
            .collect();
        if list.is_empty() {
            return None;
        }
        Some(json!({
            "layers": list,
            "means": "these layers were written under a model extended beyond the model graphs this server was given (a branch was grafted, or a field added with `extend`). \"values_not_shown\": remembered values of the layer that sit under field groups no model graph here has; they are in the layer and are NOT shown by get, scene, query or browse (`find` may still match their text). To read them, give this server the layer's model graphs, or attach it as the memory with the branch library its journal names.",
        }))
    }
}

/// The `graft` tool.
pub fn graft(s: &mut Session, req: &GraftRequest) -> Result<Value, String> {
    let started = Instant::now();
    if s.memory.is_none() {
        return Err("this server has no memory directory (--memory): it is read-only".into());
    }
    let refuse = |why: String| format!("graft: {why}. {NOT_WRITTEN}");
    let (line, graph, m, said) = {
        let s: &Session = s;
        let Some(library) = &s.branches else {
            return Err(
                "this server has no branch library (--branches): nothing can be grafted".into(),
            );
        };
        if !library.base.agrees() {
            return Err(format!("graft: {}. {NOT_WRITTEN}", library.base.refusal()));
        }
        let because = crate::memory::reason("because", req.because.as_ref())?;
        let Some(branch) = library.find(&req.branch) else {
            let said = req.branch.trim();
            let not_offered = library
                .rejected
                .iter()
                .find(|r| {
                    r.graph_id.as_deref() == Some(said)
                        || r.name
                            .as_deref()
                            .is_some_and(|n| n.eq_ignore_ascii_case(said))
                })
                .map(|r| {
                    format!(
                        " '{}' is in the library ({}) but is NOT offered: {}.",
                        said, r.file, r.why
                    )
                })
                .unwrap_or_default();
            return Err(refuse(format!(
                "no branch '{said}' is on offer.{not_offered} Branches on offer: {}",
                library.names()
            )));
        };
        let said = req.into.trim();
        let Some(m) = s.models.iter().position(|x| {
            x.graph_id == said
                || x.slug.eq_ignore_ascii_case(said)
                || x.name.eq_ignore_ascii_case(said)
        }) else {
            let names: Vec<&str> = s
                .models
                .iter()
                .enumerate()
                .filter(|(i, _)| s.denied_model(*i).is_none())
                .map(|(_, x)| x.name.as_str())
                .collect();
            return Err(refuse(format!(
                "no model '{said}'. Models: {}",
                names.join(", ")
            )));
        };
        if let Some(denied) = s.denied_model(m) {
            return Err(format!("{denied}. {NOT_WRITTEN}"));
        }
        let model = &s.models[m];
        let root = model.graph.get_root();
        let at = match req.at.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
            None => root,
            Some(a) if root.alias.as_deref() == Some(a) || root.nodeid == a => root,
            Some(a) => {
                let Some(node) = model
                    .graph
                    .nodes_slice()
                    .iter()
                    .find(|n| n.alias.as_deref() == Some(a) || n.nodeid == a)
                else {
                    return Err(refuse(format!(
                        "model {} has no node '{a}'. Attach at the model itself (leave \"at\" out) or at a field group, by its alias as `browse` lists it",
                        model.name
                    )));
                };
                // A node of a field group the tier withholds: as any tool says it.
                if let Some(ng) = node
                    .nodegroup_id
                    .as_deref()
                    .filter(|ng| s.reader.excluded_nodegroups().contains(*ng))
                {
                    return Err(format!("denied: '{a}' is out of scope for this tier (nodegroup '{ng}' was excluded at emit). {NOT_WRITTEN}"));
                }
                if node.datatype != "semantic" {
                    return Err(refuse(format!(
                        "'{a}' of model {} holds a value ({}); a branch is attached to the model itself or to a field group",
                        model.name, node.datatype
                    )));
                }
                node
            }
        };
        let property = req.property.clone().unwrap_or_default();
        if let Some(why) = link_class_refusal(&library.ontology, s, branch.graph.nodes_slice()) {
            return Err(refuse(format!("branch {}: {why}", branch.name)));
        }
        // As any tool says a thing the tier withholds: not the model, its id or its class.
        if withheld_link_misfit(&library.ontology, s, branch.graph.nodes_slice()) {
            return Err(format!("denied: branch {} has a link to a model that is out of scope for this tier, and cannot be grafted under it. {NOT_WRITTEN}", branch.name));
        }
        let targets = Targets::for_nodes(s, branch.graph.nodes_slice()).map_err(&refuse)?;
        let planned = plan(
            &library.ontology,
            &targets,
            &model.graph,
            &model.name,
            branch,
            &at.nodeid,
            &property,
        )
        .map_err(&refuse)?;
        // What the layers below say they did with this branch in this model.
        let mut also: Vec<String> = Vec::new();
        for (layer, g) in s
            .layer_grafts()
            .filter(|(_, g)| g.graph_id == model.graph_id && g.branch_graph_id == branch.graph_id)
        {
            let label = s.layer_label(layer).to_string();
            if g.sha256 != branch.sha256 {
                return Err(refuse(format!(
                    "layer {label} grafted ANOTHER VERSION of branch {} into {} (its file's SHA-256 was {}; the library's is {}): the two would share field ids and disagree on what they are",
                    branch.name, model.name, g.sha256, branch.sha256
                )));
            }
            if g.at_node != at.nodeid || g.property != property.trim() {
                return Err(refuse(format!(
                    "layer {label}, lower in this stack, grafted branch {} into {} at '{}' by {}. Grafted at '{}' by {} it would not be the same fields as that layer's. Graft it there, or not at all",
                    branch.name,
                    model.name,
                    g.at_alias.as_deref().unwrap_or(&g.at_node),
                    g.property,
                    alias_or_id(at),
                    property.trim()
                )));
            }
            if !also.contains(&label) {
                also.push(label);
            }
        }
        let fields: Vec<String> = branch
            .graph
            .nodes_slice()
            .iter()
            .filter(|n| n.datatype != "semantic")
            .map(|n| {
                format!(
                    "{} ({})",
                    n.alias.clone().unwrap_or_default(),
                    short_type(&n.datatype)
                )
            })
            .collect();
        let mut said = json!({
            "branch": branch.name, "into": model.name, "at": alias_or_id(at), "property": property.trim(),
            "holds": if branch.many { "several per record" } else { "one per record" },
            "fields": fields,
        });
        if let Some(b) = &because {
            said["because"] = json!(b);
        }
        if !also.is_empty() {
            said["same_fields_as"] = json!(also);
        }
        let graph = match planned {
            Planned::Present => {
                if s.memory.as_ref().is_some_and(|mem| {
                    mem.grafts().any(|g| {
                        g.graph_id == model.graph_id && g.branch_graph_id == branch.graph_id
                    })
                }) {
                    return Ok(json!({
                        "already_grafted": said,
                        "note": "your layer already grafted this branch here: nothing was written. Set its fields with `remember`.",
                        "source": s.source(false),
                    }));
                }
                // The model graph the server was HANDED carries the branch
                // (another party's graft, by the same rules). The model does
                // not change; the layer still records that it relies on the
                // graft, so that it replays over graphs that lack it.
                said["already_in_model"] = json!("the model graph this server was given already carries this branch here: the model is unchanged, and the graft is recorded in your layer so that it is replayed where the graph lacks it");
                None
            }
            Planned::Apply(graph) => Some(graph),
        };
        if req.dry_run {
            return Ok(
                json!({"would_graft": said, "dry_run": "nothing was written", "source": s.source(false)}),
            );
        }
        let line = Graft {
            branch: branch.name.clone(),
            branch_graph_id: branch.graph_id.clone(),
            publication: branch.publication.clone(),
            sha256: branch.sha256.clone(),
            graph_id: model.graph_id.clone(),
            at_node: at.nodeid.clone(),
            at_alias: at.alias.clone(),
            property: property.trim().to_string(),
            at: crate::memory::now(),
            models_as_made: s.models_as_made(
                std::iter::once(model.graph_id.as_str()).chain(
                    branch
                        .graph
                        .nodes_slice()
                        .iter()
                        .flat_map(ros_madair_handlers::ontology::link_declared_targets),
                ),
            ),
            because,
        };
        (line, graph, m, said)
    };
    let validate_ms = started.elapsed().as_secs_f64() * 1e3;
    // The overlay is emitted from the session's model graphs: the grafted
    // model goes in first and comes out again if the write fails.
    let old = graph.map(|graph| s.replace_model(m, *graph));
    s.models_changed();
    let (cost, reload_ms) =
        match s.write_memory_changing(Vec::new(), &[], Some(SchemaChange::Graft(line))) {
            Ok(done) => done,
            Err(e) => {
                if let Some(old) = old {
                    s.models[m] = old;
                }
                s.models_changed();
                return Err(e);
            }
        };
    let mem = s.memory.as_ref().unwrap();
    let round = |x: f64| (x * 10.0).round() / 10.0;
    Ok(json!({
        "grafted": said,
        "memory": {"facts": mem.told().count(), "grafts": mem.grafts().count(), "ms": {"validate": round(validate_ms), "emit": round(cost.emit_ms), "reload": round(reload_ms)}},
        "note": "the branch's fields are now fields of this model IN YOUR LAYER: set them with `remember` (`browse` lists them). The graft is kept in your memory journal and replayed when the server starts; it needs the same branch library. Someone who reads your layer without your model graphs does not see these fields.",
        "source": s.source(false),
    }))
}
