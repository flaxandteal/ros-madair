// SPDX-License-Identifier: AGPL-3.0-or-later
//! `find`: records by NAME, as a caller would say it ("Brannoc", "the
//! innkeeper", "that ruined tower"), across every model.
//!
//! `query` needs a model and a filter; this needs neither. It gathers records
//! through four channels and says for each candidate which one found it:
//!
//! | `match` | found by |
//! |---|---|
//! | `name` | the record's display name (its descriptor); `exact` when word for word |
//! | `name-part` | the name shares a word with the guess, no more |
//! | `alias` | a name-like text field of the record (`matched` gives the text) |
//! | `concept` | a vocabulary term the words name, which the record carries (`matched` = the term, `field` = where) |
//! | `description` / `text` | the words occur in the record's description / somewhere in its indexed text |
//!
//! and, apart from the candidates, under `related_by_meaning`:
//!
//! | `match` | found by |
//! |---|---|
//! | `concept-vector` | as `concept`, but the term was reached by MEANING (term vectors), not spelling |
//!
//! **Nothing is settled silently.** The answer is `unique` only when exactly
//! one record's name or alias is the guess word for word (case, accents,
//! punctuation and stop words aside); anything else is `candidates` (choose
//! one) or `unmatched`. A near spelling, however close and however alone, and
//! a record found through a term, a description or other text are always
//! candidates, never the answer.
//!
//! **A match by meaning is not a match by name.** A record reached only
//! through a term NEAR the words (`the barkeep` → the term Innkeeper → the two
//! innkeepers) was not found by anything the caller said: it is listed apart,
//! under `related_by_meaning`, and counts for nothing. A name that nothing
//! spells is `unmatched` whatever is related to it, and term vectors never
//! make an answer `unique` or `candidates`. A term is tried by meaning only
//! above the model's similarity floor and never as a spelling lookalike of a
//! word the model does not know (`docs/design/term-vectors.md`, "Saying
//! nothing close" and "What a vector match licenses").
//!
//! **Tier.** A record of a model some layer's tier excludes is never listed,
//! by any channel, and neither is a match through a field in an excluded
//! nodegroup: the same cut every other tool applies.

use std::collections::{HashMap, HashSet};

use ros_madair_duck::SearchOptions;
use ros_madair_query::{ConceptOp, Expr, Measure, Query, TextField};
use ros_madair_resolve::{ranked, score, Candidate, Guess, Index, IndexOptions, Item, LabelKind};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::fields::{filter_of, resolve_model_with};
use crate::request::{ModelSlot, OneOrMany};
use crate::session::{Field, Session};
use crate::slots::{Log, Pick};

/// Candidates a `find` lists when `limit` is not given, and at most.
pub const DEFAULT_FOUND: usize = 8;
pub const MAX_FOUND: usize = 25;
/// Hits fetched per text-index probe.
const PROBE: usize = 25;
/// Vocabulary terms a name is tried as, at most (spelt, then by meaning).
const TERMS_TRIED: usize = 3;
/// Records listed for one term on one field.
const PER_TERM_FIELD: usize = 6;
/// The least vector similarity for a term reached by meaning to be tried, on
/// top of the model's own floor (`SemanticState::floor`, applied by `nearest`);
/// the only bar when the model has no calibrated floor.
const VECTOR_TERM_FLOOR: f32 = 0.6;
/// Characters of a description shown with a candidate.
const SNIPPET: usize = 160;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FindRequest {
    /// The name or fragment; a list gives alternative names for the one thing.
    pub name: OneOrMany,
    /// Only records of this model.
    #[serde(default)]
    pub model: Option<ModelSlot>,
    #[serde(default)]
    pub limit: Option<u32>,
    /// A record (id, or a name `find` calls unique) the thing meant is
    /// connected to: candidates linked to it, either way, come first.
    #[serde(default)]
    pub near: Option<String>,
}

/// Which channel found a candidate. Ordered best evidence first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum How {
    Name,
    Alias,
    Concept,
    /// The name shares a word with the guess, no more.
    NamePart,
    Description,
    Text,
    ConceptVector,
}

impl How {
    pub fn as_str(&self) -> &'static str {
        match self {
            How::Name => "name",
            How::Alias => "alias",
            How::Concept => "concept",
            How::NamePart => "name-part",
            How::Description => "description",
            How::Text => "text",
            How::ConceptVector => "concept-vector",
        }
    }
}

/// One record a lookup found.
#[derive(Debug, Clone)]
pub struct Found {
    pub id: String,
    pub name: Option<String>,
    /// Index into the session's models.
    pub model: usize,
    pub how: How,
    /// The text that matched: the alias, the term's label, a description snippet.
    pub matched: Option<String>,
    /// For a term match: `Model.field`.
    pub field: Option<String>,
    /// The spelling evidence of the name or alias (0 for the other channels).
    pub lexical: f32,
    /// The name (or alias, or term) is the guess, word for word.
    pub exact: bool,
    /// Other evidence for the same record, weaker than `how`.
    pub also: Vec<String>,
    /// The record's description, when the words occur in it.
    pub snippet: Option<String>,
}

impl Found {
    pub fn to_json(&self, s: &Session) -> Value {
        let mut o = Map::new();
        o.insert("id".into(), json!(self.id));
        if let Some(n) = self.name.as_deref().filter(|n| !n.is_empty()) {
            o.insert("name".into(), json!(n));
        }
        o.insert("model".into(), json!(s.models[self.model].name));
        o.insert("match".into(), json!(self.how.as_str()));
        if let Some(m) = &self.matched {
            o.insert("matched".into(), json!(m));
        }
        if let Some(f) = &self.field {
            o.insert("field".into(), json!(f));
        }
        if self.exact {
            o.insert("exact".into(), json!(true));
        }
        if let Some(d) = &self.snippet {
            o.insert("description".into(), json!(d));
        }
        if !self.also.is_empty() {
            o.insert("also".into(), json!(self.also));
        }
        s.mark_candidate(&mut o, &self.id);
        Value::Object(o)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookupStatus {
    /// Exactly one record's name or alias is the guess, word for word.
    Unique,
    /// Several possible records, or records found only through a term, a
    /// description or other text: the caller chooses.
    Candidates,
    Unmatched,
}

impl LookupStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            LookupStatus::Unique => "unique",
            LookupStatus::Candidates => "candidates",
            LookupStatus::Unmatched => "unmatched",
        }
    }
}

/// What a lookup of one name (with its alternatives) found.
#[derive(Debug, Clone)]
pub struct Lookup {
    pub status: LookupStatus,
    /// Best first; `candidates[0]` is the answer when `status` is `Unique`.
    pub candidates: Vec<Found>,
    /// Candidates beyond the limit.
    pub more: usize,
    /// Records reached only through a term near the words by MEANING: not
    /// candidates, and no part of `status`. At most the limit.
    pub related: Vec<Found>,
    pub notes: Vec<String>,
    pub text_used: bool,
}

/// A string field that holds another NAME of the record (a title, an alias,
/// an epithet), going by what the model calls it or the property it carries.
pub fn is_name_like(field: &Field) -> bool {
    if !ros_madair_handlers::text::is_text_datatype(&field.datatype) {
        return false;
    }
    const WORDS: [&str; 9] = [
        "name", "names", "alias", "aliases", "title", "aka", "nickname", "epithet", "known",
    ];
    let said = |text: &str| {
        ros_madair_resolve::text::surface_tokens(text)
            .iter()
            .any(|t| WORDS.contains(&t.as_str()))
    };
    said(&field.alias)
        || said(&field.name)
        || field.properties.iter().any(|p| {
            let local = ros_madair_resolve::onto::local_name(p).to_lowercase();
            local.contains("name")
                || local.contains("title")
                || local.contains("label")
                || local.starts_with("p1_")
        })
}

/// The words of `name` a search is made with: its tokens without stop words
/// (all of them when it is nothing but stop words).
fn search_tokens(name: &str, irish: bool) -> Vec<String> {
    let all = ros_madair_handlers::text::tokenize(name);
    // A leading Irish article is no more a search word than "the" is.
    let lead = if irish {
        crate::lang::article_lead(&all, true)
    } else {
        0
    };
    let content: Vec<String> = all[lead..]
        .iter()
        .filter(|t| !ros_madair_resolve::text::is_stop(t))
        .cloned()
        .collect();
    let mut kept = if content.is_empty() { all } else { content };
    let mut seen = HashSet::new();
    kept.retain(|t| seen.insert(t.clone()));
    kept
}

/// `text` as compared word for word: its tokens (case, accents and
/// punctuation folded) without a leading article or demonstrative (an Irish
/// article too when `irish`: [`crate::lang::article_lead`]).
fn exact_key(text: &str, irish: bool) -> String {
    let tokens = ros_madair_handlers::text::tokenize(text);
    let lead = crate::lang::article_lead(&tokens, irish);
    tokens[lead..].join(" ")
}

fn clip(text: &str, max: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= max {
        text
    } else {
        format!("{}…", text.chars().take(max).collect::<String>())
    }
}

/// The display strings a tile value holds (a localised string, a plain
/// string, or a list of either), preferred language first.
pub(crate) fn strings_in(v: &Value, languages: &[String], out: &mut Vec<String>) {
    match v {
        Value::String(text) if !text.trim().is_empty() => out.push(text.clone()),
        Value::Array(a) => a.iter().for_each(|x| strings_in(x, languages, out)),
        Value::Object(o) => {
            let pick = languages
                .iter()
                .find_map(|l| o.get(l))
                .or_else(|| o.values().next())
                .and_then(|x| x.get("value").or(Some(x)))
                .and_then(Value::as_str);
            if let Some(text) = pick.filter(|t| !t.trim().is_empty()) {
                out.push(text.to_string());
            }
        }
        _ => {}
    }
}

struct Gather<'a> {
    s: &'a Session,
    allowed: &'a HashSet<usize>,
    /// Every record gathered, in first-seen order (stable ranking within a
    /// kind of evidence). What found each is worked out afterwards, from its
    /// name, its other names and its description.
    order: Vec<String>,
    /// Records the whole-text probe hit, whatever else found them.
    in_text: HashSet<String>,
    /// Records a name-like field's probe hit, whatever else found them.
    in_alias: HashSet<String>,
    notes: Vec<String>,
    text_used: bool,
}

impl Gather<'_> {
    fn add(&mut self, id: &str) {
        if !self.order.iter().any(|have| have == id) {
            self.order.push(id.to_string());
        }
    }

    fn note(&mut self, note: String) {
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    /// One probe of the text index. An error (a field no layer indexes) is a
    /// note, not a failure: the other channels still answer.
    fn probe(
        &mut self,
        text: &str,
        fields: Vec<TextField>,
        prefix: bool,
        model: Option<usize>,
        how: How,
    ) -> usize {
        let s = self.s;
        let opts = SearchOptions {
            fields,
            prefix,
            limit: PROBE,
            model: model.map(|m| &s.models[m].graph),
            filter: None,
        };
        match s.reader.search(text, &opts) {
            Ok(answer) => {
                self.text_used = true;
                let mut n = 0;
                for hit in &answer.hits {
                    let Some(m) = s.model_index(&hit.graph_id) else {
                        continue;
                    };
                    if self.allowed.contains(&m) {
                        if how == How::Text {
                            self.in_text.insert(hit.resource_id.clone());
                        }
                        if how == How::Alias {
                            self.in_alias.insert(hit.resource_id.clone());
                        }
                        self.add(&hit.resource_id);
                        n += 1;
                    }
                }
                n
            }
            Err(e) => {
                self.note(format!("a {} search was not possible: {e}", how.as_str()));
                0
            }
        }
    }
}

/// The models a lookup may list: every model no tier excludes, within `only`.
fn allowed_models(s: &Session, only: Option<&[usize]>) -> HashSet<usize> {
    (0..s.models.len())
        .filter(|m| s.denied_model(*m).is_none())
        .filter(|m| only.is_none_or(|o| o.contains(m)))
        .collect()
}

/// Find the records `names` (alternatives for ONE thing) may mean.
pub fn lookup(
    s: &Session,
    names: &[String],
    only: Option<&[usize]>,
    limit: usize,
) -> Result<Lookup, String> {
    let allowed = allowed_models(s, only);
    let mut g = Gather {
        s,
        allowed: &allowed,
        order: Vec::new(),
        in_text: HashSet::new(),
        in_alias: HashSet::new(),
        notes: Vec::new(),
        text_used: false,
    };
    let indexed = s.reader.has_text_index();
    let partial = !s.reader.text_unindexed().is_empty();
    let irish = s.irish();

    for name in names {
        let tokens = search_tokens(name, irish);
        if tokens.is_empty() {
            continue;
        }
        let joined = tokens.join(" ");
        if indexed {
            // The name: every word, the last as a prefix; each word alone only
            // when no name has them all.
            let n = g.probe(&joined, vec![TextField::name()], true, None, How::Name);
            if tokens.len() > 1 && n == 0 {
                for t in &tokens {
                    g.probe(t, vec![TextField::name()], true, None, How::Name);
                }
            }
            // A near spelling: names that start as a word of the guess does.
            if g.order.is_empty() {
                for t in tokens.iter().filter(|t| t.chars().count() >= 5) {
                    let stub: String = t.chars().take(3).collect();
                    g.probe(&stub, vec![TextField::name()], true, None, How::Name);
                }
            }
            // Anywhere in the indexed text: descriptions, name-like fields
            // (whose text is then read, to say so), anything else.
            let hits = g.probe(&joined, Vec::new(), false, None, How::Text);
            if hits >= PROBE {
                // The whole-text probe is full: a hit in a name-like field
                // may not be among its first, so those are asked for by name.
                for &m in &allowed {
                    let fields: Vec<TextField> = s.models[m]
                        .fields
                        .iter()
                        .filter(|f| f.text && is_name_like(f) && s.denied(f).is_none())
                        .map(|f| TextField::Path(f.reference.clone()))
                        .collect();
                    if !fields.is_empty() {
                        g.probe(&joined, fields, true, Some(m), How::Alias);
                    }
                }
            }
        }
        if !indexed || partial {
            // No text index (or not for every layer): the names are scanned.
            let mut rows = s
                .reader
                .resources_named(&tokens, PROBE)
                .map_err(|e| e.to_string())?;
            if tokens.len() > 1 && rows.len() < PROBE {
                for t in &tokens {
                    rows.extend(
                        s.reader
                            .resources_named(std::slice::from_ref(t), PROBE)
                            .map_err(|e| e.to_string())?,
                    );
                }
            }
            for (id, graph, _) in rows {
                if s.model_index(&graph).is_some_and(|m| allowed.contains(&m)) {
                    g.add(&id);
                }
            }
        }
    }
    if !indexed {
        g.note("these layers carry no text index: record names were matched by scanning them; descriptions and other text were not searched".into());
    } else if partial {
        g.note("some layers carry no text index: their record names were matched by scanning, their other text was not searched".into());
    }

    // What the records are called, and which model each is of.
    let entries = s.entries(&g.order)?;
    g.order.retain(|id| {
        entries
            .get(id)
            .is_some_and(|e| e.model.is_some_and(|m| allowed.contains(&m)))
    });

    // Other names of the text hits: the text of their name-like fields, read
    // from their tiles in one go. What the spelling makes of it decides
    // whether the hit is an alias or just text.
    let named_otherwise = |m: usize| {
        s.models[m]
            .fields
            .iter()
            .any(|f| is_name_like(f) && s.denied(f).is_none())
    };
    let read: Vec<String> = g
        .order
        .iter()
        .filter(|id| {
            (g.in_text.contains(*id) || g.in_alias.contains(*id))
                && named_otherwise(entries[*id].model.unwrap())
        })
        .take(2 * PROBE)
        .cloned()
        .collect();
    let mut aliases: HashMap<String, Vec<String>> = HashMap::new();
    if !read.is_empty() {
        let tiles = s
            .reader
            .resource_tiles_many(&read)
            .map_err(|e| e.to_string())?;
        for id in &read {
            let m = entries[id].model.unwrap();
            let mut texts = Vec::new();
            for f in s.models[m]
                .fields
                .iter()
                .filter(|f| is_name_like(f) && s.denied(f).is_none())
            {
                for t in tiles.get(id).into_iter().flatten() {
                    if let Some(v) = t.data.get(&f.node_id) {
                        strings_in(v, &s.languages, &mut texts);
                    }
                }
            }
            if !texts.is_empty() {
                aliases.insert(id.clone(), texts);
            }
        }
    }

    // Spelling evidence of each name and alias against the guess.
    let items: Vec<Item> = g
        .order
        .iter()
        .map(|id| {
            let mut item = Item::new(id.clone());
            match entries[id].name.as_deref().filter(|n| !n.trim().is_empty()) {
                Some(n) => item = item.label(LabelKind::Preferred, n),
                None => item = item.label(LabelKind::Identifier, id.clone()),
            }
            for a in aliases.get(id).into_iter().flatten() {
                item = item.label(LabelKind::Alternative, a.clone());
            }
            item
        })
        .collect();
    let index = Index::build(items, &IndexOptions::default());
    let scores = score(&index, &Guess::any(names.to_vec()), &s.params);
    let by_spelling = ranked(&index, &scores, &|_| true);
    let guesses: Vec<String> = names
        .iter()
        .map(|n| search_tokens(n, irish).join(" "))
        .collect();
    // Word for word: every token, a leading article aside.
    let keys: Vec<String> = names.iter().map(|n| exact_key(n, irish)).collect();
    let said = |text: &str| {
        let key = exact_key(text, irish);
        !key.is_empty() && keys.contains(&key)
    };

    let words: Vec<String> = guesses
        .iter()
        .flat_map(|g| g.split(' ').map(String::from))
        .collect();
    let mut out: Vec<Found> = Vec::new();
    // Every record gathered, the spelling order first; a record with no
    // spelling evidence at all (a text hit) is not in that ranking.
    let unranked = Candidate {
        item: 0,
        score: 0.0,
        leaf: 0.0,
        context: 0.0,
        via: None,
        alternative: 0,
        lexical: 0.0,
        semantic: 0.0,
    };
    let ranked_items: HashSet<usize> = by_spelling.iter().map(|c| c.item).collect();
    let rest: Vec<Candidate> = (0..index.len())
        .filter(|i| !ranked_items.contains(i))
        .map(|item| Candidate { item, ..unranked })
        .collect();
    for c in by_spelling.iter().chain(rest.iter()) {
        let id = &index.item(c.item).id;
        let entry = &entries[id];
        let via = c.via.and_then(|v| index.item(c.item).labels.get(v));
        let via_alias = via.is_some_and(|l| l.kind == LabelKind::Alternative);
        let name_exact = entry.name.as_deref().is_some_and(said);
        let alias_exact = aliases.get(id).into_iter().flatten().any(|a| said(a));
        let describes = entry.description.as_deref().filter(|d| {
            let have = ros_madair_handlers::text::tokenize(d);
            guesses
                .iter()
                .any(|g| g.split(' ').all(|w| have.iter().any(|h| h == w)))
        });
        let strong = c.lexical >= s.params.accept || name_exact || alias_exact;
        let mut also: Vec<String> = Vec::new();
        let (how, matched) = if strong {
            // The spelling bears the name (or an alias) out.
            if !name_exact && (via_alias || alias_exact) {
                let text = aliases
                    .get(id)
                    .into_iter()
                    .flatten()
                    .find(|a| said(a))
                    .cloned();
                (
                    How::Alias,
                    text.or_else(|| via.filter(|_| via_alias).map(|l| l.text.clone())),
                )
            } else {
                (How::Name, None)
            }
        } else {
            // No spelling evidence for the whole name: say everything that
            // did find it, the most specific first.
            let name_tokens = entry
                .name
                .as_deref()
                .map(ros_madair_handlers::text::tokenize)
                .unwrap_or_default();
            let mut evidence: Vec<How> = Vec::new();
            if words
                .iter()
                .any(|w| name_tokens.iter().any(|t| t.starts_with(w.as_str())))
            {
                evidence.push(How::NamePart);
            }
            if describes.is_some() {
                evidence.push(How::Description);
            }
            if g.in_text.contains(id) {
                evidence.push(How::Text);
            }
            // Reached by its first letters only, and not close: not a match.
            let Some(first) = evidence.first().copied() else {
                continue;
            };
            also = evidence[1..]
                .iter()
                .map(|h| h.as_str().to_string())
                .collect();
            (first, None)
        };
        out.push(Found {
            id: id.clone(),
            name: entry.name.clone(),
            model: entry.model.unwrap(),
            how,
            matched,
            field: None,
            lexical: if how <= How::Alias { c.lexical } else { 0.0 },
            exact: match how {
                How::Name => name_exact && strong,
                How::Alias => alias_exact,
                _ => false,
            },
            also,
            snippet: describes.map(|d| clip(d, SNIPPET)),
        });
    }

    // Terms the words name, and the records that carry them. A record already
    // listed gains the term as further evidence (and as its first, when it is
    // better than what it had).
    let mut term_more = 0usize;
    for (concept, label, by_vector) in terms_named(s, names)? {
        let exact = said(&label);
        for &m in &allowed {
            let (graph, linked) = s.graphs_around(m);
            for (f, field) in s.models[m].fields.iter().enumerate() {
                if filter_of(field) != "concept" || s.denied(field).is_some() {
                    continue;
                }
                let scope = s.scope(&[(m, f)])?;
                if scope
                    .index
                    .position(&concept)
                    .is_none_or(|i| scope.records[i] == 0)
                {
                    continue;
                }
                let q = Query {
                    model: s.models[m].graph_id.as_str().into(),
                    r#where: Some(Expr::Concept {
                        path: field.reference.clone(),
                        op: if scope.rollup {
                            ConceptOp::DescendantOrSelfOf
                        } else {
                            ConceptOp::Is
                        },
                        value: concept.clone(),
                    }),
                    measures: vec![Measure::CountRecords],
                    limit: None,
                };
                let ids = s
                    .reader
                    .resolve_page(
                        &q,
                        graph,
                        &linked,
                        &s.registry,
                        &s.expansion,
                        PER_TERM_FIELD + 1,
                        0,
                    )
                    .map_err(|e| e.to_string())?;
                if ids.len() > PER_TERM_FIELD {
                    term_more += 1;
                }
                let names_of = s.entries(&ids)?;
                let how = if by_vector {
                    How::ConceptVector
                } else {
                    How::Concept
                };
                let where_ = format!("{}.{}", s.models[m].name, field.reference);
                for id in ids.iter().take(PER_TERM_FIELD) {
                    match out.iter_mut().find(|x| x.id == *id) {
                        Some(have) if how < have.how && have.how > How::Alias => {
                            let was = have.how.as_str().to_string();
                            have.also.insert(0, was);
                            have.how = how;
                            have.matched = Some(label.clone());
                            have.field = Some(where_.clone());
                            have.exact = exact;
                        }
                        Some(have) => {
                            let note = format!("{}: {label} ({where_})", how.as_str());
                            if !have.also.contains(&note) {
                                have.also.push(note);
                            }
                        }
                        None => out.push(Found {
                            id: id.clone(),
                            name: names_of.get(id).and_then(|e| e.name.clone()),
                            model: m,
                            how,
                            matched: Some(label.clone()),
                            field: Some(where_.clone()),
                            lexical: 0.0,
                            exact,
                            also: Vec::new(),
                            snippet: None,
                        }),
                    }
                }
            }
        }
    }
    if term_more > 0 {
        g.note(format!(
            "more records carry a matching term than are listed (at most {PER_TERM_FIELD} per term and field): use `query` with a concept filter for all of them"
        ));
    }

    // Best evidence first. A name or alias the spelling bears out leads; after
    // those, a record found in more ways comes before one found in fewer
    // (evidence by meaning never counts towards that), then by kind.
    let accept = s.params.accept;
    let class = |f: &Found| match f.how {
        How::Name | How::Alias if f.exact => 0,
        How::Name | How::Alias if f.lexical >= accept => 1,
        How::Concept => 2,
        How::Name | How::Alias | How::NamePart => 3,
        How::Description => 4,
        How::Text => 5,
        How::ConceptVector => 6,
    };
    let ways = |f: &Found| {
        if class(f) <= 1 || f.how == How::ConceptVector {
            return 0;
        }
        1 + f
            .also
            .iter()
            .filter(|a| !a.starts_with("concept-vector"))
            .count()
    };
    let mut keyed: Vec<(usize, Found)> = out.into_iter().enumerate().collect();
    keyed.sort_by(|(i, a), (j, b)| {
        let lead = |f: &Found| class(f).min(2);
        lead(a)
            .cmp(&lead(b))
            .then(ways(b).cmp(&ways(a)))
            .then(class(a).cmp(&class(b)))
            .then(b.lexical.total_cmp(&a.lexical))
            .then(i.cmp(j))
    });
    // Reached by meaning only: not found by the name, listed apart.
    let (mut related, mut out): (Vec<Found>, Vec<Found>) = keyed
        .into_iter()
        .map(|(_, f)| f)
        .partition(|f| f.how == How::ConceptVector);
    related.truncate(limit);

    // Unique: exactly one record whose name or alias IS the guess, word for
    // word. A near spelling is never taken for the name, however close and
    // however alone; and a term that is itself the guess word for word, carried
    // by another record, is a second reading that keeps the answer a question.
    let mut exact = out.iter().filter(|f| class(f) == 0).count();
    let term_exact = out.iter().any(|f| f.how == How::Concept && f.exact);
    if exact > 1 {
        // Several names that are the guess only once accents are folded
        // ("Sean", "Seán"): a guess written WITH accents means the one written
        // the same way. A guess without accents does not choose.
        let texts: Vec<Vec<&str>> = out[..exact]
            .iter()
            .map(|f| match f.how {
                How::Alias => f.matched.as_deref().into_iter().collect(),
                _ => f.name.as_deref().into_iter().collect(),
            })
            .collect();
        if let Some(i) = crate::lang::accent_pick(names, &texts, irish) {
            let picked = out.remove(i);
            out.insert(0, picked);
            g.note(format!(
                "{} other record(s) have this name with different accents; the one written as you wrote it was taken.",
                exact - 1
            ));
            exact = 1;
        }
    }
    let status = if out.is_empty() {
        LookupStatus::Unmatched
    } else if exact == 1 && !term_exact {
        LookupStatus::Unique
    } else {
        LookupStatus::Candidates
    };
    let more = out.len().saturating_sub(limit);
    out.truncate(limit);
    Ok(Lookup {
        status,
        candidates: out,
        more,
        related,
        notes: g.notes,
        text_used: g.text_used,
    })
}

/// A vocabulary term a name was read as: `(concept id, label, by vector)`.
type Term = (String, String, bool);

/// The vocabulary terms `names` spell, then those they MEAN (term vectors,
/// above the similarity floor and not as spelling lookalikes), as
/// `(concept id, label, by vector)`: at most [`TERMS_TRIED`].
fn terms_named(s: &Session, names: &[String]) -> Result<Vec<Term>, String> {
    if !s.reader.has_concept_store() {
        return Ok(Vec::new());
    }
    let vocab = s.vocab()?;
    if vocab.index.is_empty() {
        return Ok(Vec::new());
    }
    let vectors = s.semantic.index_vectors(&vocab.index, true);
    let (mut spelt, mut meant): (Vec<Term>, Vec<Term>) = (Vec::new(), Vec::new());
    for name in names {
        let text = search_tokens(name, s.irish()).join(" ");
        if text.is_empty() {
            continue;
        }
        let near = s.semantic.nearest(
            &vocab.index,
            vectors.as_deref(),
            &text,
            &s.params,
            &|i| vocab.index.item(i).selectable,
            TERMS_TRIED * 2,
        );
        for (c, how) in near {
            let id = vocab.index.item(c.item).id.clone();
            let label = vocab.index.label(c.item).to_string();
            if spelt.iter().chain(meant.iter()).any(|x| x.0 == id) {
                continue;
            }
            if c.lexical >= s.params.accept {
                spelt.push((id, label, false));
            } else if matches!(how, "label-vector" | "note-vector")
                && c.semantic.max(c.leaf) >= VECTOR_TERM_FLOOR
            {
                meant.push((id, label, true));
            }
        }
    }
    spelt.extend(meant);
    spelt.truncate(TERMS_TRIED);
    Ok(spelt)
}

/// The `find` tool.
pub fn find(s: &Session, req: &FindRequest) -> Result<Value, String> {
    let names = req.name.to_vec();
    if names.is_empty() {
        return Err("find: \"name\" is empty".into());
    }
    let limit = req
        .limit
        .map(|l| l as usize)
        .unwrap_or(DEFAULT_FOUND)
        .clamp(1, MAX_FOUND);
    let mut log = Log::default();
    let only: Option<Vec<usize>> = match &req.model {
        None => None,
        Some(slot) => {
            let picked = resolve_model_with(
                &s.models,
                slot,
                "model",
                &s.params,
                &s.expansion,
                Some(&s.semantic),
                &mut log,
            )
            .and_then(|p| s.refuse_excluded(p))?;
            match picked {
                Pick::Done(p) => Some(p.models),
                Pick::Pending => return Ok(crate::tools::choices(s, &log)),
            }
        }
    };
    // With a context record, rank everything gathered before cutting to the limit.
    let mut found = lookup(
        s,
        &names,
        only.as_deref(),
        if req.near.is_some() { MAX_FOUND } else { limit },
    )?;
    // A class filter that found nothing: look once among the models of the
    // nearest broader class (an E5 Event may be the E7 Activity meant), and say so.
    if let (
        true,
        Some(picked),
        Some(crate::request::Slot::Exact(ros_madair_query::ModelRef::Class(class))),
    ) = (
        found.candidates.is_empty(),
        only.as_deref(),
        req.model.as_ref(),
    ) {
        let (wider, classes) = crate::fields::broader_models(&s.models, &s.expansion, picked);
        let wider: Vec<usize> = wider
            .into_iter()
            .filter(|m| s.denied_model(*m).is_none())
            .collect();
        if !wider.is_empty() {
            let again = lookup(
                s,
                &names,
                Some(&wider),
                if req.near.is_some() { MAX_FOUND } else { limit },
            )?;
            if !again.candidates.is_empty() {
                log.notes.push(format!(
                    "model: no record of class '{class}' (or of a class beneath it) was found by that name. These are of the broader {}: a record of it MAY be what you mean, it is not said to be of class '{class}'.",
                    classes.iter().map(|c| ros_madair_resolve::onto::readable(c)).collect::<Vec<_>>().join(" / ")
                ));
                found = again;
            }
        }
    }
    let mut near_note: Option<Value> = None;
    let mut linked: HashSet<String> = HashSet::new();
    if let Some(near) = req.near.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        match crate::scene::subject_of(s, near)? {
            Ok((id, _)) => {
                // One link away, either direction.
                let tiles = s.reader.resource_tiles(&id).map_err(|e| e.to_string())?;
                let entry = s.entries(std::slice::from_ref(&id))?;
                if let Some(m) = entry.get(&id).and_then(|e| e.model) {
                    let (by_alias, _) = crate::tools::links_of(&s.models[m], &tiles);
                    for (alias, ids) in by_alias {
                        if s.models[m]
                            .field(&alias)
                            .is_some_and(|f| s.denied(f).is_none())
                        {
                            linked.extend(ids);
                        }
                    }
                }
                let incoming = s
                    .reader
                    .links_to(std::slice::from_ref(&id), 2_000)
                    .map_err(|e| e.to_string())?;
                linked.extend(incoming.links.into_iter().map(|l| l.src_resource));
                // A stable move to the front, below any name that is the guess
                // word for word: a hint orders, it settles nothing.
                let lead = found
                    .candidates
                    .iter()
                    .take_while(|c| c.exact && c.how <= How::Alias)
                    .count();
                let (mut close, far): (Vec<Found>, Vec<Found>) = found
                    .candidates
                    .split_off(lead)
                    .into_iter()
                    .partition(|c| linked.contains(&c.id));
                let n = close.len();
                close.extend(far);
                found.candidates.extend(close);
                near_note = Some(json!({
                    "id": id,
                    "name": entry.get(&id).and_then(|e| e.name.clone()),
                    "linked_candidates": n,
                    "note": "candidates one link from this record are marked \"near\" and listed first; the status is unchanged",
                }));
            }
            Err(why) => {
                near_note = Some(
                    json!({"ignored": format!("\"near\" is not one readable record ({}): candidates are in their usual order", why["status"].as_str().unwrap_or("unmatched"))}),
                );
            }
        }
        let over = found.candidates.len().saturating_sub(limit);
        found.candidates.truncate(limit);
        found.more += over;
    }
    let mut out = Map::new();
    out.insert(
        "name".into(),
        if names.len() == 1 {
            json!(names[0])
        } else {
            json!(names)
        },
    );
    out.insert("status".into(), json!(found.status.as_str()));
    if names.len() > 1 {
        // Which of the alternative names the leading exact match was found by.
        let irish = s.irish();
        let used = found
            .candidates
            .first()
            .filter(|c| c.exact && c.how <= How::Alias)
            .and_then(|c| {
                let stored = if c.how == How::Alias {
                    c.matched.as_deref()
                } else {
                    c.name.as_deref()
                };
                let key = exact_key(stored?, irish);
                names.iter().find(|n| exact_key(n, irish) == key)
            });
        if let Some(name) = used {
            out.insert("used".into(), json!(name));
        }
    }
    out.insert(
        "candidates".into(),
        Value::Array(
            found
                .candidates
                .iter()
                .map(|f| {
                    let mut v = f.to_json(s);
                    if linked.contains(&f.id) {
                        v["near"] = json!(true);
                    }
                    v
                })
                .collect(),
        ),
    );
    if let Some(n) = near_note {
        out.insert("near".into(), n);
    }
    if found.more > 0 {
        out.insert("more".into(), json!(found.more));
    }
    let any_related = !found.related.is_empty();
    if any_related {
        out.insert(
            "related_by_meaning".into(),
            json!({
                "note": "NOT matches for the name: records that carry a vocabulary term near the words by meaning (\"matched\" is the term). They may have nothing to do with what you meant; they count for nothing in \"status\".",
                "records": found.related.iter().map(|f| f.to_json(s)).collect::<Vec<_>>(),
            }),
        );
    }
    out.insert(
        "next".into(),
        json!(match (found.status, any_related) {
            (LookupStatus::Unique, _) => "one record has exactly this name: `scene` or `get` it by id.",
            (LookupStatus::Candidates, _) => "nothing was chosen. \"match\" says what found each record; pick an id, or give a fuller name.",
            (LookupStatus::Unmatched, false) => "no record was found by name, term or text. This is not proof that none exists: try another name, or `query` a model.",
            (LookupStatus::Unmatched, true) => "no record was found by name, term or text; \"related_by_meaning\" lists records of a related KIND only, not this name. This is not proof that none exists: try another name, or `query` a model.",
        }),
    );
    // Nothing found by NAME (nothing at all, or only through text or a term):
    // on a head whose words inflect, the likeliest reason is the form sent.
    if found.status != LookupStatus::Unique
        && !found.candidates.iter().any(|c| c.how <= How::Alias)
        && s.base_form_hint().is_some()
    {
        out.insert("base_form".into(), json!(crate::lang::UNMATCHED_NOTE));
    }
    let mut notes = found.notes;
    notes.extend(log.notes);
    if !notes.is_empty() {
        out.insert("notes".into(), json!(notes));
    }
    out.insert("semantic".into(), s.semantic.status_json());
    out.insert("source".into(), s.source(found.text_used));
    Ok(Value::Object(out))
}
