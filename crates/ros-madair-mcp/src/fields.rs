// SPDX-License-Identifier: AGPL-3.0-or-later
//! Resolving **model** and **field** slots against the model graphs. Needs no
//! head: everything here is read from the graphs the server was given.
//!
//! - An exact reference resolves to itself, by the IR's own rules, with no
//!   fuzzy matching. A plain string that names nothing is then read as a guess
//!   (and the answer says so).
//! - A guessed model matches on name, slug and the labels of its classes; a
//!   `class` beside the guess is a hard constraint.
//! - A guessed field matches on name, alias, its class and property labels and
//!   the node path above it. `class` (the field's own node) and `domain_class`
//!   (its parent node) are hard constraints. `property` is evidence: a field
//!   that carries it gains [`PROPERTY_EVIDENCE`], one that carries a DIFFERENT
//!   property loses as much, and one with no property recorded is untouched.

use std::collections::HashSet;

use ros_madair_duck::OntologyExpansion;
use ros_madair_query::{FieldRef, ModelRef, NodePredicate};
use ros_madair_resolve::onto::{distinct_matches, label_forms, readable};
use ros_madair_resolve::text::norm;
use ros_madair_resolve::{
    decide_ranked, ranked, score, Candidate, Guess, Index, IndexOptions, Item, LabelKind, Params,
    Scores, Status,
};
use serde_json::{json, Value};

use crate::request::{FieldSlot, GuessKind, GuessSpec, ModelSlot, Slot};
use crate::semantic::SemanticState;
use crate::session::{Field, Model};
use crate::slots::{CandidateOut, Log, Pick, ResolvedSlot, SlotReport, SlotStatus, CANDIDATE_CAP};

/// What a property given beside a field guess is worth when the candidate
/// carries it (and costs when the candidate carries a different one). Larger
/// than the gap between an exact name and a poor one plus full hierarchy
/// context, so the property decides between two annotated fields; a field with
/// no property recorded keeps its name score and can still win on it.
pub const PROPERTY_EVIDENCE: f32 = 0.6;

/// What kind of field a slot needs (the structure check: the operator must fit
/// the field's type).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    Concept,
    Link,
    Range,
    Bbox,
    Any,
}

impl Want {
    pub fn fits(&self, field: &Field) -> bool {
        match self {
            Want::Concept => field.predicate == NodePredicate::Concept,
            Want::Link => field.predicate == NodePredicate::Link,
            Want::Range => field.predicate == NodePredicate::Range,
            Want::Bbox => field.predicate == NodePredicate::Bbox,
            Want::Any => true,
        }
    }
    pub fn describe(&self) -> &'static str {
        match self {
            Want::Concept => "a concept or reference field",
            Want::Link => "a link (resource-instance) field",
            Want::Range => "a date or number field",
            Want::Bbox => "a geometry field",
            Want::Any => "a field",
        }
    }
}

/// What a filter kind is called, for a field of each type.
pub fn filter_of(field: &Field) -> &'static str {
    match field.predicate {
        NodePredicate::Concept => "concept",
        NodePredicate::Range => "range",
        NodePredicate::Bbox => "bbox",
        NodePredicate::Link => "link",
        NodePredicate::Detail if field.text => "text",
        NodePredicate::Detail => "none",
    }
}

/// A resolved model slot.
pub struct ModelPick {
    /// Indices into the session's models: one, or every model of a class.
    pub models: Vec<usize>,
    /// What the typed query carries: the graph id, or the class as given.
    pub reference: ModelRef,
}

/// A resolved field slot.
pub struct FieldPick {
    /// `(model, field)` for every scope model that has the field.
    pub fields: Vec<(usize, usize)>,
    /// What the typed query carries.
    pub reference: FieldRef,
}

fn looks_like_id(s: &str) -> bool {
    let hex = s.chars().filter(|c| c.is_ascii_hexdigit()).count();
    s.contains("://") || (s.len() == 36 && s.matches('-').count() == 4 && hex == 32)
}

fn names_of(models: &[Model], which: &[usize]) -> String {
    which
        .iter()
        .map(|m| models[*m].name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn model_candidate(m: &Model, matched: &str) -> CandidateOut {
    let mut c = CandidateOut {
        id: m.graph_id.clone(),
        label: m.name.clone(),
        matched: matched.to_string(),
        records: m.records,
        ..Default::default()
    };
    if !m.classes.is_empty() {
        c.extra.insert("classes".into(), json!(m.classes));
    }
    c
}

fn matched_text(index: &Index, c: &Candidate, names: &[String]) -> String {
    let mut out = match c.via {
        Some(l) => {
            let label = &index.item(c.item).labels[l];
            if label.kind == LabelKind::Preferred {
                label.kind.as_str().to_string()
            } else {
                format!("{} \"{}\"", label.kind.as_str(), label.text)
            }
        }
        None => String::new(),
    };
    if names.len() > 1 {
        if let Some(n) = names.get(c.alternative) {
            if !out.is_empty() {
                out.push_str(", ");
            }
            out.push_str(&format!("via \"{n}\""));
        }
    }
    out
}

/// The distinct IRIs a short ontology term names among `stored`; `Err` with a
/// pending slot when it names two different ones, `Ok(empty)` when none.
fn settle_term(
    given: &str,
    stored: &[&str],
    slot: &str,
    what: &str,
    log: &mut Log,
) -> Option<Vec<String>> {
    let found = distinct_matches(given, stored.iter().copied());
    if found.len() > 1 {
        log.pending.push(
            SlotReport::new(slot, SlotStatus::Ambiguous)
                .guess(&[given.to_string()], &[])
                .note(format!(
                    "'{given}' names {} different {what} among the candidates; give the full IRI or a prefixed name.",
                    found.len()
                ))
                .candidates(
                    found
                        .iter()
                        .map(|iri| CandidateOut {
                            id: iri.to_string(),
                            label: readable(iri),
                            ..Default::default()
                        })
                        .collect(),
                ),
        );
        return None;
    }
    Some(found.into_iter().map(String::from).collect())
}

/// Every term an expansion's lists know (their keys and members). Where the
/// server was given the ontology these are ALL its classes (or properties),
/// carried by a model or not.
fn known_terms(lists: &std::collections::HashMap<String, Vec<String>>) -> Vec<&str> {
    let mut out: Vec<&str> = lists
        .iter()
        .flat_map(|(k, v)| std::iter::once(k.as_str()).chain(v.iter().map(String::as_str)))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// [`settle_term`] among `stored`; when that finds nothing, among the terms
/// the expansion knows (a class of the ontology that nothing here carries
/// itself, such as a broader one).
fn settle_known(
    given: &str,
    stored: &[&str],
    lists: &std::collections::HashMap<String, Vec<String>>,
    slot: &str,
    what: &str,
    log: &mut Log,
) -> Option<Vec<String>> {
    let found = settle_term(given, stored, slot, what, log)?;
    if !found.is_empty() || lists.is_empty() {
        return Some(found);
    }
    settle_term(given, &known_terms(lists), slot, what, log)
}

/// The classes among `carried` that are ABOVE `wanted` in the expansion's
/// lists, nearest only: a class is dropped when another of them lies beneath
/// it. A record of such a class MAY be a `wanted` (an E5 Event may be an E7
/// Activity); it is not said to be one.
fn nearest_broader(expansion: &OntologyExpansion, wanted: &str, carried: &[&str]) -> Vec<String> {
    let above: Vec<&str> = {
        let mut a: Vec<&str> = carried
            .iter()
            .copied()
            .filter(|c| {
                *c != wanted
                    && expansion
                        .sub_classes
                        .get(*c)
                        .is_some_and(|subs| subs.iter().any(|s| s == wanted))
            })
            .collect();
        a.sort_unstable();
        a.dedup();
        a
    };
    above
        .iter()
        .filter(|a| {
            !above.iter().any(|b| {
                b != *a
                    && expansion
                        .sub_classes
                        .get(**a)
                        .is_some_and(|subs| subs.iter().any(|s| s == b))
            })
        })
        .map(|a| a.to_string())
        .collect()
}

/// The models of the nearest class ABOVE those `picked` carry (and not among
/// `picked`), with those classes: where a search within a class found nothing,
/// the next place to look. Empty without an ontology's lists.
pub fn broader_models(
    models: &[Model],
    expansion: &OntologyExpansion,
    picked: &[usize],
) -> (Vec<usize>, Vec<String>) {
    let stored: Vec<&str> = models
        .iter()
        .flat_map(|m| m.classes.iter().map(String::as_str))
        .collect();
    let mut classes: Vec<String> = picked
        .iter()
        .flat_map(|&m| models[m].classes.iter())
        .flat_map(|c| nearest_broader(expansion, c, &stored))
        .collect();
    classes.sort_unstable();
    classes.dedup();
    let which = (0..models.len())
        .filter(|m| !picked.contains(m) && models[*m].classes.iter().any(|c| classes.contains(c)))
        .collect();
    (which, classes)
}

pub fn resolve_model(
    models: &[Model],
    slot: &ModelSlot,
    slot_path: &str,
    params: &Params,
    expansion: &OntologyExpansion,
    log: &mut Log,
) -> Result<Pick<ModelPick>, String> {
    resolve_model_with(models, slot, slot_path, params, expansion, None, log)
}

/// A candidate's `match` reason, when the semantic channel ranked it.
fn with_match(mut c: CandidateOut, reason: &str) -> CandidateOut {
    c.extra.insert("match".into(), json!(reason));
    c
}

/// [`resolve_model`] with the semantic channel, when the session has one: a
/// guess is then ranked by spelling AND meaning, and an unmatched guess comes
/// back with the nearest models by either. Resolution itself still needs
/// lexical evidence.
pub fn resolve_model_with(
    models: &[Model],
    slot: &ModelSlot,
    slot_path: &str,
    params: &Params,
    expansion: &OntologyExpansion,
    semantic: Option<&SemanticState>,
    log: &mut Log,
) -> Result<Pick<ModelPick>, String> {
    let semantic = semantic.filter(|s| s.is_active());
    let spec = match slot {
        Slot::Exact(ModelRef::Class(class)) => {
            let carrying = |c: &str| -> Vec<usize> {
                (0..models.len())
                    .filter(|&m| {
                        models[m]
                            .classes
                            .iter()
                            .any(|s| expansion.class_matches(c, s))
                    })
                    .collect()
            };
            let mut have: Vec<&str> = models
                .iter()
                .flat_map(|m| m.classes.iter().map(String::as_str))
                .collect();
            have.sort_unstable();
            have.dedup();
            let mut reference = class.clone();
            let mut which = carrying(class);
            // With the ontology in hand: a short form of one of ITS classes, and,
            // failing a model of that class or beneath it, the nearest class above.
            let known = known_terms(&expansion.sub_classes);
            if which.is_empty() && !known.is_empty() {
                if !class.contains("://") {
                    let found = distinct_matches(class, known.iter().copied());
                    match found.len() {
                        0 => {}
                        1 => {
                            reference = found[0].to_string();
                            which = carrying(&reference);
                        }
                        n => {
                            return Err(format!(
                                "{slot_path}: '{class}' names {n} classes of the ontology ({}); give the full IRI",
                                found.join(", ")
                            ))
                        }
                    }
                }
                if which.is_empty() {
                    let near = nearest_broader(expansion, &reference, &have);
                    if let [one] = near.as_slice() {
                        log.notes.push(format!(
                            "{slot_path}: no model is of class {} or of a class beneath it. The nearest class a model carries is the broader {}: its records MAY be {}, they are not said to be.",
                            readable(&reference),
                            readable(one),
                            readable(&reference)
                        ));
                        reference = one.clone();
                        which = carrying(&reference);
                    }
                }
            }
            if which.is_empty() {
                return Err(format!(
                    "{slot_path}: no model declares class '{class}' ({}). Classes declared: {}",
                    if known.is_empty() {
                        "an exact class reference is matched as written"
                    } else {
                        "nor a class the ontology places beneath it, nor a single nearest class above it"
                    },
                    if have.is_empty() {
                        "none".to_string()
                    } else {
                        have.join(", ")
                    }
                ));
            }
            for m in &which {
                log.names
                    .insert(models[*m].graph_id.clone(), json!(models[*m].name));
            }
            return Ok(Pick::Done(ModelPick {
                models: which,
                reference: ModelRef::Class(reference),
            }));
        }
        Slot::Exact(ModelRef::Id(s)) => {
            let mut which: Vec<usize> = (0..models.len())
                .filter(|&m| {
                    models[m].graph_id == *s || models[m].slug == *s || models[m].name == *s
                })
                .collect();
            if which.is_empty() {
                let lower = s.to_lowercase();
                which = (0..models.len())
                    .filter(|&m| models[m].slug == lower || models[m].name.to_lowercase() == lower)
                    .collect();
            }
            match which.len() {
                1 => {
                    let m = &models[which[0]];
                    log.names.insert(m.graph_id.clone(), json!(m.name));
                    return Ok(Pick::Done(ModelPick {
                        reference: ModelRef::Id(m.graph_id.clone()),
                        models: which,
                    }));
                }
                0 if looks_like_id(s) => {
                    return Err(format!(
                        "{slot_path}: no model with id '{s}'. Models: {}",
                        names_of(models, &(0..models.len()).collect::<Vec<_>>())
                    ));
                }
                0 => {
                    log.notes.push(format!(
                        "{slot_path}: '{s}' is not a model id, slug or name; it was read as a guess."
                    ));
                    GuessSpec::from_plain(s)
                }
                _ => {
                    log.pending.push(
                        SlotReport::new(slot_path, SlotStatus::Ambiguous)
                            .guess(std::slice::from_ref(s), &[])
                            .note("several models have this name; pass one by id.")
                            .candidates(
                                which
                                    .iter()
                                    .map(|m| model_candidate(&models[*m], "name"))
                                    .collect(),
                            ),
                    );
                    return Ok(Pick::Pending);
                }
            }
        }
        Slot::Guess(spec) => spec.clone(),
    };

    let names = spec.names();
    if names.is_empty() {
        return Err(format!("{slot_path}: the guess is empty"));
    }
    if spec.kind == GuessKind::Description {
        return Err(format!(
            "{slot_path}: a model cannot be found by description; give a name or a class. Call `overview` for the models."
        ));
    }
    // The class constraint (hard).
    let mut allowed: Vec<bool> = vec![true; models.len()];
    if let Some(class) = &spec.class {
        let stored: Vec<&str> = models
            .iter()
            .flat_map(|m| m.classes.iter().map(String::as_str))
            .collect();
        let Some(found) = settle_known(
            class,
            &stored,
            &expansion.sub_classes,
            &format!("{slot_path}.class"),
            "classes",
            log,
        ) else {
            return Ok(Pick::Pending);
        };
        let fits = |m: usize, wanted: &[String]| {
            models[m]
                .classes
                .iter()
                .any(|s| wanted.iter().any(|w| expansion.class_matches(w, s)))
        };
        // No model of the class or beneath it: the nearest broader class a model carries.
        let broader: Vec<String> =
            if !found.is_empty() && !(0..models.len()).any(|m| fits(m, &found)) {
                let mut near: Vec<String> = found
                    .iter()
                    .flat_map(|w| nearest_broader(expansion, w, &stored))
                    .collect();
                near.sort_unstable();
                near.dedup();
                near
            } else {
                Vec::new()
            };
        if !broader.is_empty() {
            log.notes.push(format!(
                "{slot_path}.class: no model is of class {} or of a class beneath it; models of the broader {} were considered: their records MAY be of that class, they are not said to be.",
                found.iter().map(|c| readable(c)).collect::<Vec<_>>().join(" / "),
                broader.iter().map(|c| readable(c)).collect::<Vec<_>>().join(" / ")
            ));
        }
        let found = if broader.is_empty() { found } else { broader };
        if found.is_empty() || !(0..models.len()).any(|m| fits(m, &found)) {
            let mut have: Vec<&str> = stored.clone();
            have.sort_unstable();
            have.dedup();
            log.pending.push(
                SlotReport::new(&format!("{slot_path}.class"), SlotStatus::Unmatched)
                    .guess(std::slice::from_ref(class), &[])
                    .note("no model carries this class, or one the ontology (if the server has it) places beneath it (a class beside a guess is a hard constraint). The classes models carry are listed.")
                    .candidates(
                        have.iter()
                            .map(|iri| CandidateOut {
                                id: iri.to_string(),
                                label: readable(iri),
                                ..Default::default()
                            })
                            .collect(),
                    ),
            );
            return Ok(Pick::Pending);
        }
        for (m, ok) in allowed.iter_mut().enumerate() {
            *ok = fits(m, &found);
        }
    }
    let items: Vec<Item> = models
        .iter()
        .enumerate()
        .map(|(m, model)| {
            let mut item = Item::new(m.to_string()).label(LabelKind::Preferred, model.name.clone());
            if norm(&model.slug) != norm(&model.name) {
                item = item.label(LabelKind::Alias, model.slug.replace('-', " "));
            }
            for form in model.classes.iter().flat_map(|c| label_forms(c)) {
                item = item.label(LabelKind::Ontology, form);
            }
            item
        })
        .collect();
    let index = Index::build(items, &IndexOptions::default());
    let mut guess = Guess::any(names.clone());
    for h in spec.hints() {
        guess = guess.under(h);
    }
    let vectors = semantic.and_then(|s| s.index_vectors(&index, false));
    let (scores, used) = match semantic {
        Some(s) => s.score(&index, vectors.as_deref(), &guess, params),
        None => (score(&index, &guess, params), *params),
    };
    let lexical_params = params;
    let params = &used;
    let all = ranked(&index, &scores, &|i| allowed[i]);
    let spelt = (semantic.is_some() && vectors.is_some()).then(|| {
        ranked(&index, &score(&index, &guess, lexical_params), &|i| {
            allowed[i]
        })
    });
    let (outcome, disagreement) = match semantic {
        Some(s) => {
            let d = s.decide(
                &all,
                params,
                spelt.as_deref(),
                lexical_params,
                &guess,
                CANDIDATE_CAP,
            );
            (d.outcome, d.disagreement)
        }
        None => (decide_ranked(&all, params, CANDIDATE_CAP), false),
    };
    let out = |c: &Candidate| {
        let o = model_candidate(&models[c.item], &matched_text(&index, c, &names));
        match semantic {
            Some(s) => with_match(o, s.evidence(c).as_str()),
            None => o,
        }
    };
    match outcome.status {
        Status::Resolved => {
            let c = &outcome.candidates[0];
            let model = &models[c.item];
            log.names.insert(model.graph_id.clone(), json!(model.name));
            log.resolved.push(ResolvedSlot {
                slot: slot_path.to_string(),
                guess: names.clone(),
                id: model.graph_id.clone(),
                label: model.name.clone(),
                path: String::new(),
                matched: matched_text(&index, c, &names),
                records: model.records,
            });
            crate::explain::alternatives(
                log,
                slot_path,
                &names,
                &spec.hints(),
                c,
                &index,
                lexical_params,
                semantic,
                vectors.as_deref(),
                &|i| allowed[i],
                &|_| {},
                &|i| model_candidate(&models[i], "").to_json(),
            );
            Ok(Pick::Done(ModelPick {
                models: vec![c.item],
                reference: ModelRef::Id(model.graph_id.clone()),
            }))
        }
        Status::Ambiguous => {
            let mut report = SlotReport::new(slot_path, SlotStatus::Ambiguous)
                .guess(&names, &spec.hints())
                .candidates(outcome.candidates.iter().map(out).collect());
            let by_class = outcome.candidates.iter().all(|c| {
                c.via
                    .is_some_and(|l| index.item(c.item).labels[l].kind == LabelKind::Ontology)
            });
            if by_class {
                report = report.note("these models share the class matched; to query all of them at once pass \"model\": {\"class\": \"<IRI>\"}.");
            }
            if disagreement {
                report = report.note(crate::semantic::DISAGREEMENT_NOTE);
            }
            log.pending.push(report);
            Ok(Pick::Pending)
        }
        Status::Unmatched => {
            // Recall first: every model allowed, nearest first, then the rest.
            let mut list: Vec<CandidateOut> = all.iter().map(out).collect();
            for (m, model) in models.iter().enumerate() {
                if allowed[m] && !all.iter().any(|c| c.item == m) {
                    list.push(model_candidate(model, ""));
                }
            }
            log.pending.push(
                SlotReport::new(slot_path, SlotStatus::Unmatched)
                    .guess(&names, &spec.hints())
                    .note(if semantic.is_some() {
                        "no model name, slug or class label matches by spelling. The models are listed, nearest first by spelling and meaning (\"match\" says which); none was chosen for you. `overview` describes them."
                    } else {
                        "no model name, slug or class label matches. The models are listed, nearest first; `overview` describes them."
                    })
                    .candidates(list),
            );
            Ok(Pick::Pending)
        }
    }
}

fn field_path(models: &[Model], scope: &[usize], m: usize, f: usize) -> String {
    let model = &models[m];
    let field = &model.fields[f];
    // The names of the nodes above it, then its own.
    let mut names: Vec<&str> = Vec::new();
    let parts: Vec<&str> = field.path.split('.').collect();
    for i in 1..parts.len() {
        let prefix = parts[..i].join(".");
        if let Some(parent) = model.fields.iter().find(|x| x.path == prefix) {
            names.push(parent.name.as_str());
        }
    }
    names.push(field.name.as_str());
    let _ = scope;
    format!("{} > {}", model.name, names.join(" > "))
}

pub(crate) fn field_candidate(
    models: &[Model],
    scope: &[usize],
    m: usize,
    f: usize,
    matched: &str,
) -> CandidateOut {
    let field = &models[m].fields[f];
    let mut c = CandidateOut {
        id: field.reference.clone(),
        label: field.name.clone(),
        path: field_path(models, scope, m, f),
        matched: matched.to_string(),
        ..Default::default()
    };
    c.extra.insert("datatype".into(), json!(field.datatype));
    c.extra.insert("filter".into(), json!(filter_of(field)));
    if !field.classes.is_empty() {
        c.extra
            .insert("class".into(), json!(field.classes.join(", ")));
    }
    if !field.properties.is_empty() {
        c.extra
            .insert("property".into(), json!(field.properties.join(", ")));
    }
    if scope.len() > 1 {
        c.extra.insert("model".into(), json!(models[m].graph_id));
    }
    c
}

/// The refusal for a field in a nodegroup the tier cut, in the compiler's words.
fn denied(field: &Field, excluded: &HashSet<String>) -> Option<String> {
    let ng = field.nodegroup.as_deref()?;
    excluded.contains(ng).then(|| {
        format!(
            "denied: '{}' is out of scope for this tier (nodegroup '{ng}' was excluded at emit)",
            field.reference
        )
    })
}

/// The matcher's view of the fields of `scope`: one item per scope model
/// (context only) and per field, and which `(model, field)` each item is.
pub fn field_index(models: &[Model], scope: &[usize]) -> (Index, Vec<Option<(usize, usize)>>) {
    let mut items: Vec<Item> = Vec::new();
    let mut owner: Vec<Option<(usize, usize)>> = Vec::new();
    for &m in scope {
        let model = &models[m];
        let mut item = Item::new(format!("m{m}")).label(LabelKind::Preferred, model.name.clone());
        if norm(&model.slug) != norm(&model.name) {
            item = item.label(LabelKind::Alias, model.slug.replace('-', " "));
        }
        items.push(item.context_only());
        owner.push(None);
        for (f, field) in model.fields.iter().enumerate() {
            let mut item = Item::new(format!("m{m}:{}", field.path))
                .label(LabelKind::Preferred, field.name.clone());
            let alias = field.alias.replace('_', " ");
            if norm(&alias) != norm(&field.name) {
                item = item.label(LabelKind::Alias, alias);
            }
            for form in field
                .classes
                .iter()
                .chain(&field.properties)
                .flat_map(|t| label_forms(t))
            {
                item = item.label(LabelKind::Ontology, form);
            }
            let parent = field
                .path
                .rfind('.')
                .map(|i| format!("m{m}:{}", &field.path[..i]))
                .unwrap_or_else(|| format!("m{m}"));
            item = item.parent(parent);
            if let Some(d) = &field.description {
                item = item.note(d.clone());
            }
            items.push(item);
            owner.push(Some((m, f)));
        }
    }
    (Index::build(items, &IndexOptions::default()), owner)
}

#[allow(clippy::too_many_arguments)]
pub fn resolve_field(
    models: &[Model],
    scope: &[usize],
    slot: &FieldSlot,
    want: Want,
    slot_path: &str,
    params: &Params,
    expansion: &OntologyExpansion,
    excluded: &HashSet<String>,
    log: &mut Log,
) -> Result<Pick<FieldPick>, String> {
    resolve_field_with(
        models, scope, slot, want, slot_path, params, expansion, excluded, None, log,
    )
}

/// [`resolve_field`] with the semantic channel, when the session has one: a
/// field can then be found by what it MEANS (`usage` for a field named
/// `role`), as a candidate to choose, never as a silent resolution.
#[allow(clippy::too_many_arguments)]
pub fn resolve_field_with(
    models: &[Model],
    scope: &[usize],
    slot: &FieldSlot,
    want: Want,
    slot_path: &str,
    params: &Params,
    expansion: &OntologyExpansion,
    excluded: &HashSet<String>,
    semantic: Option<&SemanticState>,
    log: &mut Log,
) -> Result<Pick<FieldPick>, String> {
    let semantic = semantic.filter(|s| s.is_active());
    let scope_names = names_of(models, scope);
    let fitting = |limit: usize| -> String {
        let mut v: Vec<&str> = scope
            .iter()
            .flat_map(|m| models[*m].fields.iter())
            .filter(|f| want.fits(f) && denied(f, excluded).is_none())
            .map(|f| f.reference.as_str())
            .collect();
        v.sort_unstable();
        v.dedup();
        let more = v.len().saturating_sub(limit);
        let mut s = v.into_iter().take(limit).collect::<Vec<_>>().join(", ");
        if more > 0 {
            s.push_str(&format!(" (+{more} more; see `browse`)"));
        }
        if s.is_empty() {
            "none".into()
        } else {
            s
        }
    };
    let spec = match slot {
        Slot::Exact(FieldRef::Alias(s)) => {
            let found: Vec<(usize, usize)> = scope
                .iter()
                .flat_map(|&m| {
                    models[m]
                        .fields
                        .iter()
                        .enumerate()
                        .filter(|(_, f)| f.alias == *s || f.path == *s)
                        .map(move |(f, _)| (m, f))
                })
                .collect();
            if found.is_empty() {
                log.notes.push(format!(
                    "{slot_path}: '{s}' is not a field alias of {scope_names}; it was read as a guess."
                ));
                GuessSpec::from_plain(s)
            } else {
                let ok: Vec<(usize, usize)> = found
                    .iter()
                    .copied()
                    .filter(|(m, f)| want.fits(&models[*m].fields[*f]))
                    .collect();
                if ok.is_empty() {
                    let f = &models[found[0].0].fields[found[0].1];
                    return Err(format!(
                        "{slot_path}: '{s}' is a {} field ({}); this condition needs {}. Fields of {scope_names} that fit: {}. To ask only whether '{s}' has a value, use {{\"has_value\": {{\"path\": \"{s}\"}}}} or {{\"missing\": {{\"path\": \"{s}\"}}}} (any field type)",
                        f.datatype,
                        match filter_of(f) {
                            "none" => "not filterable by value; read it with `get`".to_string(),
                            k => format!("it takes a `{k}` condition"),
                        },
                        want.describe(),
                        fitting(12)
                    ));
                }
                for (m, f) in &ok {
                    if let Some(refusal) = denied(&models[*m].fields[*f], excluded) {
                        return Err(refusal);
                    }
                }
                return Ok(Pick::Done(FieldPick {
                    fields: ok,
                    reference: FieldRef::Alias(s.clone()),
                }));
            }
        }
        Slot::Exact(FieldRef::Property(p)) => {
            let found: Vec<(usize, usize)> = scope
                .iter()
                .flat_map(|&m| {
                    models[m]
                        .fields
                        .iter()
                        .enumerate()
                        .filter(|(_, f)| {
                            want.fits(f)
                                && f.properties
                                    .iter()
                                    .any(|s| expansion.property_matches(p, s))
                        })
                        .map(move |(f, _)| (m, f))
                })
                .collect();
            if want == Want::Link {
                // The IR addresses a link by property itself: unchanged.
                return Ok(Pick::Done(FieldPick {
                    fields: found,
                    reference: FieldRef::Property(p.clone()),
                }));
            }
            // Elsewhere the IR takes an alias; the property must single one out.
            let mut aliases: Vec<&str> = found
                .iter()
                .map(|(m, f)| models[*m].fields[*f].reference.as_str())
                .collect();
            aliases.sort_unstable();
            aliases.dedup();
            return match aliases.len() {
                0 => Err(format!(
                    "{slot_path}: no field of {scope_names} that is {} carries property '{p}' (an exact property reference is matched as written). Fields that fit: {}",
                    want.describe(),
                    fitting(12)
                )),
                1 => {
                    for (m, f) in &found {
                        if let Some(refusal) = denied(&models[*m].fields[*f], excluded) {
                            return Err(refusal);
                        }
                    }
                    let reference = aliases[0].to_string();
                    Ok(Pick::Done(FieldPick {
                        fields: found,
                        reference: FieldRef::Alias(reference),
                    }))
                }
                _ => {
                    log.pending.push(
                        SlotReport::new(slot_path, SlotStatus::Ambiguous)
                            .guess(std::slice::from_ref(p), &[])
                            .note("several fields carry this property; this condition takes one field. Pass its alias.")
                            .candidates(
                                found
                                    .iter()
                                    .filter(|(m, f)| denied(&models[*m].fields[*f], excluded).is_none())
                                    .map(|(m, f)| field_candidate(models, scope, *m, *f, "property"))
                                    .collect(),
                            ),
                    );
                    Ok(Pick::Pending)
                }
            };
        }
        Slot::Guess(spec) => spec.clone(),
    };

    let names = spec.names();
    if names.is_empty() {
        return Err(format!("{slot_path}: the guess is empty"));
    }
    let (index, owner) = field_index(models, scope);
    let field_at = |i: usize| -> Option<&Field> { owner[i].map(|(m, f)| &models[m].fields[f]) };

    // Hard constraints: the kind the operator needs, and the classes.
    let mut allowed: Vec<bool> = (0..index.len())
        .map(|i| field_at(i).is_some_and(|f| want.fits(f)))
        .collect();
    for (given, what, sub_slot, get) in [
        (
            &spec.class,
            "classes",
            "class",
            (|f: &Field| &f.classes) as fn(&Field) -> &Vec<String>,
        ),
        (
            &spec.domain_class,
            "classes",
            "domain_class",
            |f: &Field| &f.domain_classes,
        ),
    ] {
        let Some(given) = given else { continue };
        let stored: Vec<&str> = (0..index.len())
            .filter(|&i| allowed[i])
            .filter_map(field_at)
            .flat_map(|f| get(f).iter().map(String::as_str))
            .collect();
        let Some(found) = settle_known(
            given,
            &stored,
            &expansion.sub_classes,
            &format!("{slot_path}.{sub_slot}"),
            what,
            log,
        ) else {
            return Ok(Pick::Pending);
        };
        if found.is_empty() {
            let mut have = stored.clone();
            have.sort_unstable();
            have.dedup();
            log.pending.push(
                SlotReport::new(&format!("{slot_path}.{sub_slot}"), SlotStatus::Unmatched)
                    .guess(std::slice::from_ref(given), &[])
                    .note(format!(
                        "no field of {scope_names} that is {} carries this class (a class beside a guess is a hard constraint). The classes such fields carry are listed.",
                        want.describe()
                    ))
                    .candidates(
                        have.iter()
                            .map(|iri| CandidateOut {
                                id: iri.to_string(),
                                label: readable(iri),
                                ..Default::default()
                            })
                            .collect(),
                    ),
            );
            return Ok(Pick::Pending);
        }
        #[allow(clippy::needless_range_loop)]
        for i in 0..index.len() {
            if allowed[i] {
                allowed[i] = field_at(i).is_some_and(|f| {
                    get(f)
                        .iter()
                        .any(|s| found.iter().any(|w| expansion.class_matches(w, s)))
                });
            }
        }
    }

    let vectors = semantic.and_then(|s| s.index_vectors(&index, false));
    if let (GuessKind::Description, Some(s)) = (spec.kind, semantic) {
        // By meaning: field descriptions where the models have them, field
        // names where they do not.
        let found = s.described(
            &index,
            vectors.as_deref(),
            &names,
            &|i| allowed[i],
            CANDIDATE_CAP,
        );
        if found.offers.is_empty() && !found.floor.is_none() {
            log.pending.push(
                SlotReport::new(slot_path, SlotStatus::Unmatched)
                    .guess(&names, &[])
                    .note(format!(
                        "no field of {scope_names} is close to this description by meaning (nearest similarity {:.2}; this model's floor is {:.2}), so nothing is listed. Describe it another way; `browse` with this model lists every field.",
                        found.withheld.nearest_note, found.floor.note
                    )),
            );
            return Ok(Pick::Pending);
        }
        let found: Vec<Candidate> = found.offers.iter().map(|o| o.candidate).collect();
        log.pending.push(
            SlotReport::new(slot_path, SlotStatus::Described)
                .guess(&names, &[])
                .note("matched by meaning against field descriptions (and names, for fields with none); choose one and pass its id.")
                .candidates(
                    found
                        .iter()
                        .filter_map(|c| owner[c.item])
                        .filter(|(m, f)| denied(&models[*m].fields[*f], excluded).is_none())
                        .map(|(m, f)| {
                            let how = if models[m].fields[f].description.is_some() {
                                "description"
                            } else {
                                "name (it has no description)"
                            };
                            with_match(field_candidate(models, scope, m, f, how), "note-vector")
                        })
                        .collect(),
                ),
        );
        return Ok(Pick::Pending);
    }
    if spec.kind == GuessKind::Description {
        let Some(found) =
            ros_madair_resolve::describe(&index, &names.join(" "), &|i| allowed[i], CANDIDATE_CAP)
        else {
            log.pending.push(
                SlotReport::new(slot_path, SlotStatus::Unmatched)
                    .guess(&names, &[])
                    .note(format!(
                        "the models carry no field descriptions, so a description cannot be matched; give a name. `browse` lists the fields of {scope_names}."
                    )),
            );
            return Ok(Pick::Pending);
        };
        log.pending.push(
            SlotReport::new(slot_path, SlotStatus::Described)
                .guess(&names, &[])
                .note("matched against field descriptions; choose one and pass its id.")
                .candidates(
                    found
                        .iter()
                        .filter_map(|c| owner[c.item])
                        .filter(|(m, f)| denied(&models[*m].fields[*f], excluded).is_none())
                        .map(|(m, f)| field_candidate(models, scope, m, f, "description"))
                        .collect(),
                ),
        );
        return Ok(Pick::Pending);
    }

    let mut guess = Guess::any(names.clone());
    for h in spec.hints() {
        guess = guess.under(h);
    }
    let (mut scores, used) = match semantic {
        Some(s) => s.score(&index, vectors.as_deref(), &guess, params),
        None => (score(&index, &guess, params), *params),
    };
    // Spelling alone, the referee of a blended decision (same evidence added).
    let mut spelt_scores =
        (semantic.is_some() && vectors.is_some()).then(|| score(&index, &guess, params));
    let lexical_params = params;
    let params = &used;

    // The property: evidence, not a filter.
    let bump = |scores: &mut Scores, iri: &str| {
        #[allow(clippy::needless_range_loop)]
        for i in 0..index.len() {
            let Some(f) = field_at(i) else { continue };
            if !allowed[i] || f.properties.is_empty() {
                continue;
            }
            let carries = f
                .properties
                .iter()
                .any(|s| expansion.property_matches(iri, s));
            let delta = if carries {
                PROPERTY_EVIDENCE
            } else {
                -PROPERTY_EVIDENCE
            };
            scores.leaf[i] = (scores.leaf[i] + delta).max(0.0);
            // Acceptance is judged on the lexical evidence; the property is part of it.
            scores.lexical[i] = (scores.lexical[i] + delta).max(0.0);
            scores.score[i] = (scores.score[i] + delta).max(0.0);
        }
    };
    let mut property_iri: Option<String> = None;
    if let Some(given) = &spec.property {
        let stored: Vec<&str> = (0..index.len())
            .filter(|&i| allowed[i])
            .filter_map(field_at)
            .flat_map(|f| f.properties.iter().map(String::as_str))
            .collect();
        let Some(found) = settle_known(
            given,
            &stored,
            &expansion.sub_properties,
            &format!("{slot_path}.property"),
            "properties",
            log,
        ) else {
            return Ok(Pick::Pending);
        };
        match found.into_iter().next() {
            None => log.notes.push(format!(
                "{slot_path}: \"property\": \"{given}\" is not recorded on any candidate; used as a hint only."
            )),
            Some(iri) => {
                bump(&mut scores, &iri);
                if let Some(s) = spelt_scores.as_mut() {
                    bump(s, &iri);
                }
                property_iri = Some(iri);
            }
        }
    }
    let carries = |i: usize| -> bool {
        match (&property_iri, field_at(i)) {
            (Some(iri), Some(f)) => f
                .properties
                .iter()
                .any(|s| expansion.property_matches(iri, s)),
            _ => false,
        }
    };
    let matched = |c: &Candidate| -> String {
        let mut s = matched_text(&index, c, &names);
        if carries(c.item) {
            if !s.is_empty() {
                s.push_str(" + ");
            }
            s.push_str(&format!(
                "property {}",
                readable(property_iri.as_deref().unwrap_or(""))
            ));
        }
        s
    };

    let all = ranked(&index, &scores, &|i| allowed[i]);
    let spelt = spelt_scores
        .as_ref()
        .map(|s| ranked(&index, s, &|i| allowed[i]));
    let (outcome, disagreement) = match semantic {
        Some(s) => {
            let d = s.decide(
                &all,
                params,
                spelt.as_deref(),
                lexical_params,
                &guess,
                CANDIDATE_CAP,
            );
            (d.outcome, d.disagreement)
        }
        None => (decide_ranked(&all, params, CANDIDATE_CAP), false),
    };
    let is_denied =
        |c: &Candidate| owner[c.item].and_then(|(m, f)| denied(&models[m].fields[f], excluded));
    let out = |c: &Candidate| {
        let (m, f) = owner[c.item].expect("only fields are candidates");
        let o = field_candidate(models, scope, m, f, &matched(c));
        match semantic {
            Some(s) => with_match(o, s.evidence(c).as_str()),
            None => o,
        }
    };
    let settled: Candidate = match outcome.status {
        Status::Resolved => outcome.candidates[0],
        Status::Ambiguous => {
            let present: Vec<&Candidate> = outcome
                .candidates
                .iter()
                .filter(|c| is_denied(c).is_none())
                .collect();
            let cut = outcome.candidates.len() - present.len();
            if cut > 0 && present.len() == 1 {
                log.notes.push(format!(
                    "{slot_path}: {cut} equally matching field(s) are out of scope for this tier (excluded at emit) and were not considered."
                ));
                *present[0]
            } else if present.is_empty() {
                return Err(is_denied(&outcome.candidates[0]).unwrap());
            } else {
                let mut report = SlotReport::new(slot_path, SlotStatus::Ambiguous)
                    .guess(&names, &spec.hints())
                    .candidates(present.iter().map(|c| out(c)).collect());
                if cut > 0 {
                    report = report.note(format!(
                        "{cut} equally matching field(s) are out of scope for this tier (excluded at emit)."
                    ));
                }
                if disagreement {
                    report = report.note(crate::semantic::DISAGREEMENT_NOTE);
                }
                log.pending.push(report);
                return Ok(Pick::Pending);
            }
        }
        Status::Unmatched => {
            let offers = semantic.and_then(|s| {
                let present: Vec<Candidate> = all
                    .iter()
                    .filter(|c| is_denied(c).is_none())
                    .copied()
                    .collect();
                s.offers(
                    &index,
                    vectors.as_deref(),
                    &present,
                    &names,
                    &spec.hints(),
                    &|i| {
                        allowed[i]
                            && owner[i].is_some_and(|(m, f)| {
                                denied(&models[m].fields[f], excluded).is_none()
                            })
                    },
                    CANDIDATE_CAP,
                )
            });
            let list: Vec<CandidateOut> = match &offers {
                Some(offered) => offered
                    .offers
                    .iter()
                    .map(|o| {
                        let c = &o.candidate;
                        let (m, f) = owner[c.item].expect("only fields are candidates");
                        let how = if o.evidence != ros_madair_resolve::Evidence::NoteVector {
                            matched(c)
                        } else if models[m].fields[f].description.is_some() {
                            "description".to_string()
                        } else {
                            "name (it has no description)".to_string()
                        };
                        with_match(
                            field_candidate(models, scope, m, f, &how),
                            o.evidence.as_str(),
                        )
                    })
                    .collect(),
                None => all
                    .iter()
                    .filter(|c| is_denied(c).is_none())
                    .map(out)
                    .collect(),
            };
            let mut report = SlotReport::new(slot_path, SlotStatus::Unmatched)
                .guess(&names, &spec.hints())
                .note(if let Some(offered) = &offers {
                    format!(
                        "no field of {scope_names} that is {} matches by spelling. {} `browse` with this model lists every field.",
                        want.describe(),
                        offered.note()
                    )
                } else {
                    format!(
                        "no field of {scope_names} that is {} matches. The nearest are listed; `browse` with this model lists every field.",
                        want.describe()
                    )
                });
            if list.is_empty() {
                report = report.note(format!("Fields that fit: {}.", fitting(CANDIDATE_CAP)));
            }
            log.pending.push(report.candidates(list));
            return Ok(Pick::Pending);
        }
    };
    let c = settled;
    if let Some(refusal) = is_denied(&c) {
        return Err(refusal);
    }
    let (m, f) = owner[c.item].expect("a field");
    let field = &models[m].fields[f];
    log.resolved.push(ResolvedSlot {
        slot: slot_path.to_string(),
        guess: names.clone(),
        id: field.reference.clone(),
        label: field.name.clone(),
        path: field_path(models, scope, m, f),
        matched: matched(&c),
        records: None,
    });
    crate::explain::alternatives(
        log,
        slot_path,
        &names,
        &spec.hints(),
        &c,
        &index,
        lexical_params,
        semantic,
        vectors.as_deref(),
        // What a name alone would settle on among the fields present.
        &|i| {
            allowed[i]
                && owner[i].is_some_and(|(m, f)| denied(&models[m].fields[f], excluded).is_none())
        },
        &|scores| {
            if let Some(iri) = &property_iri {
                bump(scores, iri);
            }
        },
        &|i| {
            owner[i]
                .map(|(m, f)| field_candidate(models, scope, m, f, "").to_json())
                .unwrap_or(Value::Null)
        },
    );
    // The same field in the other models of a class scope.
    let mut fields = vec![(m, f)];
    for &other in scope {
        if other != m {
            if let Some(i) = models[other]
                .fields
                .iter()
                .position(|x| x.reference == field.reference && want.fits(x))
            {
                fields.push((other, i));
            }
        }
    }
    Ok(Pick::Done(FieldPick {
        fields,
        reference: FieldRef::Alias(field.reference.clone()),
    }))
}
