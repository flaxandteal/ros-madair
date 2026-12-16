// SPDX-License-Identifier: AGPL-3.0-or-later
//! Turning a request with guesses into the typed IR, in dependency order:
//! models, then fields within them, then concepts within each field's
//! vocabulary scope, with the structure checks along the way (the operator
//! fits the field's type; a hop can exist; a tier-excluded field is refused in
//! the compiler's words).
//!
//! Either every slot settles and a [`Plan`] comes back, or the slots that did
//! not are in the [`Log`] as pending and nothing runs. A slot that depends on a
//! pending one (a concept whose field is unsettled) is not evaluated at all.

use std::collections::BTreeMap;

use ros_madair_duck::{PathShape, Reach, ShapeStep, SummaryAnswer, SummaryRow};
use ros_madair_query::{ConceptOp, Expr, FacetSpec, FieldRef, Measure, ModelRef, Query};
use ros_madair_resolve::{describe, ranked, score, Candidate, Guess, LabelKind, Status};
use serde_json::json;

use crate::fields::{resolve_field_with, resolve_model_with, FieldPick, ModelPick, Want};
use crate::request::{
    ConceptOpIn, GExpr, GFacet, GuessKind, GuessSpec, QueryRequest, Scalar, Slot, ValueSlot,
};
use crate::session::{Scope, Session};
use crate::slots::{CandidateOut, Log, Pick, ResolvedSlot, SlotReport, SlotStatus, CANDIDATE_CAP};

/// A fully typed query, ready to run.
pub struct Plan {
    pub query: Query,
    /// The models `Query.model` ranges over (one, or those of a class).
    pub models: Vec<usize>,
    pub facets: Vec<FacetSpec>,
}

pub struct Resolver<'a> {
    pub session: &'a Session,
    pub log: Log,
}

fn looks_like_id(s: &str) -> bool {
    let hex = s.chars().filter(|c| c.is_ascii_hexdigit()).count();
    s.contains("://") || (s.len() == 36 && s.matches('-').count() == 4 && hex == 32)
}

/// A concept of a scope as a candidate.
pub fn concept_candidate(scope: &Scope, i: usize, matched: &str) -> CandidateOut {
    let item = scope.index.item(i);
    let mut c = CandidateOut {
        id: item.id.clone(),
        label: scope.index.label(i).to_string(),
        path: scope.index.path_string(i),
        matched: matched.to_string(),
        records: Some(scope.records[i]),
        in_scope: Some(scope.origin(i).to_string()),
        ..Default::default()
    };
    let chains = scope.index.paths(i, 3);
    if chains.len() > 1 {
        c.extra.insert(
            "also_under".into(),
            json!(chains[1..]
                .iter()
                .map(|ch| crate::slots::short_path(&scope.index.render(ch)))
                .collect::<Vec<_>>()),
        );
    }
    c
}

/// What a note-channel hit matched: the term's scope note, or, for a term
/// that has none, its label standing in for one.
fn note_wording(scope: &Scope, i: usize) -> &'static str {
    if scope.index.item(i).note.is_some() {
        "scope note"
    } else {
        "label (it has no scope note)"
    }
}

fn matched_text(scope: &Scope, c: &Candidate, names: &[String]) -> String {
    let mut out = match c.via {
        Some(l) => {
            let label = &scope.index.item(c.item).labels[l];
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

impl<'a> Resolver<'a> {
    pub fn new(session: &'a Session) -> Self {
        Resolver {
            session,
            log: Log::default(),
        }
    }

    fn model(
        &mut self,
        slot: &crate::request::ModelSlot,
        path: &str,
    ) -> Result<Pick<ModelPick>, String> {
        resolve_model_with(
            &self.session.models,
            slot,
            path,
            &self.session.params,
            &self.session.expansion,
            Some(&self.session.semantic),
            &mut self.log,
        )
        .and_then(|p| self.session.refuse_excluded(p))
    }

    pub fn field(
        &mut self,
        scope: &[usize],
        slot: &crate::request::FieldSlot,
        want: Want,
        path: &str,
    ) -> Result<Pick<FieldPick>, String> {
        resolve_field_with(
            &self.session.models,
            scope,
            slot,
            want,
            path,
            &self.session.params,
            &self.session.expansion,
            self.session.reader.excluded_nodegroups(),
            Some(&self.session.semantic),
            &mut self.log,
        )
    }

    fn field_names(&self, fields: &[(usize, usize)]) -> String {
        fields
            .iter()
            .map(|(m, f)| {
                format!(
                    "{}.{}",
                    self.session.models[*m].name, self.session.models[*m].fields[*f].reference
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Resolve a concept within the vocabulary scope of `fields`.
    pub fn concept(
        &mut self,
        fields: &[(usize, usize)],
        slot: &ValueSlot,
        path: &str,
    ) -> Result<Pick<String>, String> {
        let scope = self.session.scope(fields)?;
        let vocab = self.session.vocab()?;
        let field_names = self.field_names(fields);
        let spec = match slot {
            Slot::Exact(id) => {
                let at = scope.index.position(id);
                let known = at.is_some() || vocab.concepts.contains_key(id);
                if known || looks_like_id(id) {
                    let label = at
                        .map(|i| scope.index.label(i).to_string())
                        .or_else(|| vocab.label(id).map(String::from));
                    if let Some(label) = label {
                        if label != *id {
                            self.log.names.insert(id.clone(), json!(label));
                        }
                    }
                    if !at.is_some_and(|i| scope.in_scope(i)) {
                        self.log.notes.push(format!(
                            "{path}: concept '{id}' is not in the vocabulary of {field_names} (neither declared for it nor used by any record), so this condition matches nothing."
                        ));
                    }
                    return Ok(Pick::Done(id.clone()));
                }
                self.log.notes.push(format!(
                    "{path}: '{id}' is not a concept id; it was read as a guess."
                ));
                GuessSpec::from_plain(id)
            }
            Slot::Guess(spec) => spec.clone(),
        };
        let names = spec.names();
        if names.is_empty() {
            return Err(format!("{path}: the guess is empty"));
        }
        let hints = spec.hints();
        let in_scope = |i: usize| scope.in_scope(i);
        let scope_size = (0..scope.index.len())
            .filter(|&i| scope.in_scope(i))
            .count();
        let browse_hint =
            format!("`browse` with this model and field walks the vocabulary of {field_names}.");

        // The semantic channel, when the session has one: the stored vectors
        // of this scope's strings (kept for the session, like the scope).
        let semantic = &self.session.semantic;
        let vectors = semantic.index_vectors(&scope.index, true);
        if let (GuessKind::Description, Some(iv)) = (spec.kind, vectors.as_deref()) {
            // By meaning, against scope notes (a term with none stands in
            // with its label). Still never resolved: a list to choose from.
            let found =
                semantic.described(&scope.index, Some(iv), &names, &in_scope, CANDIDATE_CAP);
            if found.offers.is_empty() && !found.floor.is_none() {
                // Nothing over the floor: say so, list nothing.
                self.log.pending.push(
                    SlotReport::new(path, SlotStatus::Unmatched)
                        .guess(&names, &hints)
                        .note(format!(
                            "no scope note in the vocabulary of {field_names} ({scope_size} concepts) is close to this description (nearest similarity {:.2}; this model's floor is {:.2}), so nothing is listed and nothing was guessed. Describe it another way, or give a name. {browse_hint}",
                            found.withheld.nearest_note, found.floor.note
                        )),
                );
                return Ok(Pick::Pending);
            }
            let found: Vec<Candidate> = found.offers.iter().map(|o| o.candidate).collect();
            self.log.pending.push(
                SlotReport::new(path, SlotStatus::Described)
                    .guess(&names, &hints)
                    .note("matched by meaning against scope notes, best first; a description is never resolved for you. Choose one and pass its id.")
                    .candidates(
                        found
                            .iter()
                            .map(|c| {
                                let mut out = concept_candidate(&scope, c.item, note_wording(&scope, c.item));
                                out.extra.insert("match".into(), json!("note-vector"));
                                out
                            })
                            .collect(),
                    ),
            );
            crate::explain::relate(&scope, self.log.pending.last_mut().expect("just pushed"));
            return Ok(Pick::Pending);
        }
        if spec.kind == GuessKind::Description {
            if !scope.index.has_notes() {
                self.log.pending.push(
                    SlotReport::new(path, SlotStatus::Unmatched)
                        .guess(&names, &hints)
                        .note(format!(
                            "this head carries no scope notes for the vocabulary of {field_names}, so a description cannot be matched and nothing was guessed. Give a name instead. {browse_hint}"
                        )),
                );
                return Ok(Pick::Pending);
            }
            let found = describe(&scope.index, &names.join(" "), &in_scope, CANDIDATE_CAP)
                .unwrap_or_default();
            self.log.pending.push(
                SlotReport::new(path, SlotStatus::Described)
                    .guess(&names, &hints)
                    .note("matched against scope notes, best first; a description is never resolved for you. Choose one and pass its id.")
                    .candidates(found.iter().map(|c| concept_candidate(&scope, c.item, "scope note")).collect()),
            );
            return Ok(Pick::Pending);
        }

        let mut guess = Guess::any(names.clone());
        for h in &hints {
            guess = guess.under(h.clone());
        }
        let (scores, params) = semantic.score(
            &scope.index,
            vectors.as_deref(),
            &guess,
            &self.session.params,
        );
        let all = ranked(&scope.index, &scores, &in_scope);
        // Blended: what spelling alone says is the referee (it may veto a
        // resolution, never grant one).
        let blended = vectors.is_some() && semantic.is_active();
        let spelt = blended.then(|| {
            ranked(
                &scope.index,
                &score(&scope.index, &guess, &self.session.params),
                &in_scope,
            )
        });
        let decision = semantic.decide(
            &all,
            &params,
            spelt.as_deref(),
            &self.session.params,
            &guess,
            CANDIDATE_CAP,
        );
        let mut outcome = decision.outcome;
        if outcome.status == Status::Ambiguous {
            // Terms that tie only because accents are folded: a guess written
            // WITH accents means the term written the same way.
            let texts: Vec<Vec<&str>> = outcome
                .candidates
                .iter()
                .map(|c| {
                    scope
                        .index
                        .item(c.item)
                        .labels
                        .iter()
                        .map(|l| l.text.as_str())
                        .collect()
                })
                .collect();
            if let Some(i) = crate::lang::accent_pick(&names, &texts, self.session.irish()) {
                let others = outcome.candidates.len() - 1;
                outcome.candidates = vec![outcome.candidates[i]];
                outcome.status = Status::Resolved;
                self.log.notes.push(format!(
                    "{path}: {others} other term(s) differ from this one only by accents; the one written as you wrote it was taken."
                ));
            }
        }
        match outcome.status {
            Status::Resolved => {
                let c = &outcome.candidates[0];
                let id = scope.index.item(c.item).id.clone();
                let label = scope.index.label(c.item).to_string();
                if label != id {
                    self.log.names.insert(id.clone(), json!(label));
                }
                self.log.resolved.push(ResolvedSlot {
                    slot: path.to_string(),
                    guess: names.clone(),
                    id: id.clone(),
                    label,
                    path: scope.index.path_string(c.item),
                    matched: format!(
                        "{} ({})",
                        matched_text(&scope, c, &names),
                        scope.origin(c.item)
                    ),
                    records: Some(scope.records[c.item]),
                });
                // The family the term sits in. An exact match on a leaf ("red")
                // says nothing of the group it belongs to ("red colors"), which
                // is often what was meant: give the immediate broader term with
                // ITS rolled-up count, and say when the term has narrower terms
                // or no records.
                let mut family = serde_json::Map::new();
                if scope.rollup {
                    let broader = scope
                        .index
                        .parents(c.item)
                        .iter()
                        .map(|p| *p as usize)
                        .find(|p| !scope.index.item(*p).id.starts_with("collection:"));
                    if let Some(p) = broader {
                        let mut b = serde_json::Map::new();
                        b.insert("id".into(), json!(scope.index.item(p).id));
                        if scope.index.label(p) != scope.index.item(p).id {
                            b.insert("label".into(), json!(scope.index.label(p)));
                        }
                        b.insert("records".into(), json!(scope.records[p]));
                        family.insert("broader".into(), serde_json::Value::Object(b));
                    }
                    let narrower = scope
                        .index
                        .children(c.item)
                        .iter()
                        .filter(|k| scope.in_scope(**k as usize))
                        .count();
                    if narrower > 0 {
                        family.insert("narrower".into(), json!(narrower));
                    }
                }
                if scope.records[c.item] == 0 {
                    family.insert(
                        "no_records".into(),
                        json!(if scope.rollup {
                            "no record carries this term or a narrower one"
                        } else {
                            "no record carries this term"
                        }),
                    );
                }
                if !family.is_empty() {
                    self.log
                        .extras
                        .insert(path.to_string(), serde_json::Value::Object(family));
                }
                crate::explain::alternatives(
                    &mut self.log,
                    path,
                    &names,
                    &hints,
                    c,
                    &scope.index,
                    &self.session.params,
                    Some(semantic),
                    vectors.as_deref(),
                    &in_scope,
                    &|_| {},
                    &|i| concept_candidate(&scope, i, "").to_json(),
                );
                Ok(Pick::Done(id))
            }
            Status::Ambiguous => {
                self.log.pending.push(
                    SlotReport::new(path, SlotStatus::Ambiguous)
                        .guess(&names, &hints)
                        .note(if decision.disagreement {
                            crate::semantic::DISAGREEMENT_NOTE
                        } else {
                            "these match equally; choose by path and records and pass the id, or add \"under\"."
                        })
                        .candidates(
                            outcome
                                .candidates
                                .iter()
                                .map(|c| {
                                    let mut out = concept_candidate(&scope, c.item, &matched_text(&scope, c, &names));
                                    if blended {
                                        out.extra.insert("match".into(), json!(semantic.evidence(c).as_str()));
                                    }
                                    out
                                })
                                .collect(),
                        ),
                );
                crate::explain::relate(&scope, self.log.pending.last_mut().expect("just pushed"));
                Ok(Pick::Pending)
            }
            Status::Unmatched => {
                // With the semantic channel: the nearest by spelling and by
                // meaning, merged by rank, each saying which found it.
                let offers = semantic.offers(
                    &scope.index,
                    vectors.as_deref(),
                    &all,
                    &names,
                    &hints,
                    &in_scope,
                    CANDIDATE_CAP,
                );
                let mut list: Vec<CandidateOut> = match &offers {
                    Some(offered) => offered
                        .offers
                        .iter()
                        .map(|o| {
                            let how = if o.evidence == ros_madair_resolve::Evidence::NoteVector {
                                note_wording(&scope, o.candidate.item).to_string()
                            } else {
                                matched_text(&scope, &o.candidate, &names)
                            };
                            let mut out = concept_candidate(&scope, o.candidate.item, &how);
                            out.extra.insert("match".into(), json!(o.evidence.as_str()));
                            out
                        })
                        .collect(),
                    None => all
                        .iter()
                        .take(CANDIDATE_CAP)
                        .map(|c| {
                            concept_candidate(&scope, c.item, &matched_text(&scope, c, &names))
                        })
                        .collect(),
                };
                let mut report = SlotReport::new(path, SlotStatus::Unmatched).guess(&names, &hints);
                if let (Some(offered), true) = (&offers, scope_size > 0) {
                    report = report.note(format!(
                        "nothing in the vocabulary of {field_names} ({scope_size} concepts) matches by spelling. {} {browse_hint}",
                        offered.note()
                    ));
                } else if scope_size == 0 {
                    report = report.note(format!(
                        "{field_names} has no values in this head and no vocabulary declared for it that the head carries."
                    ));
                } else {
                    // Recall first: fill up with the field's most used terms.
                    if list.len() < CANDIDATE_CAP {
                        let mut rest: Vec<usize> = (0..scope.index.len())
                            .filter(|&i| {
                                scope.in_scope(i)
                                    && !all.iter().take(CANDIDATE_CAP).any(|c| c.item == i)
                            })
                            .collect();
                        rest.sort_by(|a, b| {
                            scope.records[*b].cmp(&scope.records[*a]).then(a.cmp(b))
                        });
                        let nearest = list.len();
                        list.extend(
                            rest.into_iter()
                                .take(CANDIDATE_CAP - nearest)
                                .map(|i| concept_candidate(&scope, i, "")),
                        );
                        report = report.note(format!(
                            "nothing in the vocabulary of {field_names} ({scope_size} concepts) matches well. Listed: the {nearest} nearest, then the most used. Try other names (\"guess\" takes a list) or a broader term. {browse_hint}"
                        ));
                    } else {
                        report = report.note(format!(
                            "nothing in the vocabulary of {field_names} ({scope_size} concepts) matches well. The nearest are listed. Try other names (\"guess\" takes a list) or a broader term. {browse_hint}"
                        ));
                    }
                }
                // Is it a known term of another vocabulary?
                let global = score(&vocab.index, &guess, &self.session.params);
                let elsewhere = ranked(&vocab.index, &global, &|i| {
                    let id = &vocab.index.item(i).id;
                    !scope.index.position(id).is_some_and(|j| scope.in_scope(j))
                })
                .iter()
                .filter(|c| c.leaf >= 0.95)
                .count();
                if elsewhere > 0 {
                    report = report.note(format!(
                        "{elsewhere} concept(s) with this name exist in the head's vocabulary but outside this field's scope; they are not offered."
                    ));
                }
                let by_meaning = offers.is_some();
                self.log.pending.push(report.candidates(list));
                if by_meaning {
                    // A list by meaning often holds a term and its broader term.
                    crate::explain::relate(
                        &scope,
                        self.log.pending.last_mut().expect("just pushed"),
                    );
                }
                Ok(Pick::Pending)
            }
        }
    }

    /// The summary rows of the given link fields: `(target graph or None, edges)`.
    fn link_targets(&self, fields: &[(usize, usize)]) -> (bool, BTreeMap<Option<String>, u64>) {
        let (known, rows): (bool, Vec<SummaryRow>) =
            match self.session.reader.relationships(None, None, None) {
                SummaryAnswer::Known(r) => (true, r),
                SummaryAnswer::Unknown { partial } => (false, partial),
            };
        let mut out: BTreeMap<Option<String>, u64> = BTreeMap::new();
        for r in rows {
            if fields
                .iter()
                .any(|(m, f)| self.session.models[*m].fields[*f].node_id == r.src_node)
            {
                *out.entry(r.tgt_graph.clone()).or_default() += r.edge_count;
            }
        }
        (known, out)
    }

    fn target_candidates(
        &self,
        targets: &BTreeMap<Option<String>, u64>,
        declared: &[String],
    ) -> Vec<CandidateOut> {
        let mut ids: Vec<(String, Option<u64>)> = targets
            .iter()
            .filter_map(|(g, n)| g.clone().map(|g| (g, Some(*n))))
            .collect();
        for d in declared {
            if !ids.iter().any(|(g, _)| g == d) {
                ids.push((d.clone(), None));
            }
        }
        ids.into_iter()
            .map(|(g, links)| {
                let mut c = CandidateOut {
                    id: g.clone(),
                    label: self
                        .session
                        .model_index(&g)
                        .map(|m| self.session.models[m].name.clone())
                        .unwrap_or_default(),
                    ..Default::default()
                };
                match links {
                    Some(n) => c.extra.insert("links".into(), json!(n)),
                    None => c.extra.insert(
                        "links".into(),
                        json!("declared by the model; none in this head"),
                    ),
                };
                c
            })
            .collect()
    }

    /// Structure check for a hop: can a link through `fields` reach `target`?
    /// Refuses only on an exact "no" (every layer has a summary and no row,
    /// external ones included, reaches it).
    fn check_reach(
        &mut self,
        fields: &[(usize, usize)],
        from: &[usize],
        target: &ModelPick,
        path: &str,
    ) -> bool {
        let (known, targets) = self.link_targets(fields);
        let field_names = self.field_names(fields);
        let unreachable = match &target.reference {
            ModelRef::Id(g) => {
                known && !targets.contains_key(&Some(g.clone())) && !targets.contains_key(&None)
            }
            ModelRef::Class(class) => {
                // By class: what the relationship summary can rule out.
                let start = from
                    .iter()
                    .find_map(|m| self.session.models[*m].classes.first().cloned());
                let shape = PathShape {
                    start_class: start,
                    steps: vec![ShapeStep {
                        property: None,
                        class: Some(class.clone()),
                    }],
                };
                self.session
                    .reader
                    .can_reach_expanding(&shape, &self.session.expansion)
                    == Reach::No
            }
        };
        if !unreachable {
            return true;
        }
        let declared: Vec<String> = fields
            .iter()
            .flat_map(|(m, f)| self.session.models[*m].fields[*f].target_models.clone())
            .collect();
        let what = match &target.reference {
            ModelRef::Id(g) => self
                .session
                .model_index(g)
                .map(|m| self.session.models[m].name.clone())
                .unwrap_or_else(|| g.clone()),
            ModelRef::Class(c) => format!("class {c}"),
        };
        let mut report = SlotReport::new(path, SlotStatus::Unmatched).note(format!(
            "no link through {field_names} reaches {what} in this head, so this hop cannot match anything."
        ));
        if targets.is_empty() {
            report = report.note("That field has no links at all here.");
        } else {
            report = report.note("What it does reach is listed.");
        }
        self.log
            .pending
            .push(report.candidates(self.target_candidates(&targets, &declared)));
        false
    }

    fn alias(pick: &FieldPick) -> String {
        match &pick.reference {
            FieldRef::Alias(a) => a.clone(),
            FieldRef::Property(p) => p.clone(),
        }
    }

    /// The `(lower, upper)` keys of a human value on an ordered field: the first
    /// and last day of a date, or a number twice.
    fn quantize(
        &self,
        fields: &[(usize, usize)],
        alias: &str,
        raw: &Scalar,
        path: &str,
    ) -> Result<(i64, i64), String> {
        let (m, _) = fields.first().ok_or_else(|| format!("{path}: no field"))?;
        ros_madair_compile::quantize_ordered_bounds(
            &self.session.models[*m].graph,
            alias,
            &self.session.registry,
            &raw.raw(),
        )
        .map_err(|e| format!("{path}: {}", e.0))
    }

    /// Say, once per field, how many of a dated field's values are not in the
    /// ordered store and so cannot match the condition or facet just resolved.
    fn note_unindexed(&mut self, fields: &[(usize, usize)]) {
        for (m, f) in fields {
            let field = &self.session.models[*m].fields[*f];
            let Some(c) = self.session.reader.date_coverage_of(&field.node_id) else {
                continue;
            };
            if !self.log.dated.contains(&(*m, *f)) {
                self.log.dated.push((*m, *f));
            }
            if c.approximate > 0 || c.uncertain > 0 {
                let note = format!(
                    "'{}' ({}): {} values of this field are marked approximate and {} uncertain; they match by their dates as written, and a result whose value is so marked says so in \"qualified\"",
                    field.reference, self.session.models[*m].name, c.approximate, c.uncertain
                );
                if !self.log.notes.contains(&note) {
                    self.log.notes.push(note);
                }
            }
            if c.unindexed == 0 {
                continue;
            }
            let note = format!(
                "'{}' ({}): {} of {} values of this field are not indexed and cannot match a date condition or be counted in a date facet: {}",
                field.reference,
                self.session.models[*m].name,
                c.unindexed,
                c.values,
                ros_madair_handlers::unreadable_dates_why(&c.datatype)
            );
            if !self.log.notes.contains(&note) {
                self.log.notes.push(note);
            }
        }
    }

    /// Resolve one filter node. `None` = something beneath it is pending.
    pub fn expr(&mut self, e: &GExpr, scope: &[usize], path: &str) -> Result<Option<Expr>, String> {
        Ok(match e {
            GExpr::All(parts) | GExpr::Any(parts) | GExpr::OnTile(parts) => {
                let tag = match e {
                    GExpr::All(_) => "all",
                    GExpr::Any(_) => "any",
                    _ => "on_tile",
                };
                let mut out = Vec::with_capacity(parts.len());
                let mut pending = false;
                for (i, p) in parts.iter().enumerate() {
                    match self.expr(p, scope, &format!("{path}.{tag}[{i}]"))? {
                        Some(x) => out.push(x),
                        None => pending = true,
                    }
                }
                if pending {
                    return Ok(None);
                }
                Some(match e {
                    GExpr::All(_) => Expr::All(out),
                    GExpr::Any(_) => Expr::Any(out),
                    _ => Expr::OnTile(out),
                })
            }
            GExpr::Not(inner) => self
                .expr(inner, scope, &format!("{path}.not"))?
                .map(|x| Expr::Not(Box::new(x))),
            GExpr::Concept {
                path: field,
                op,
                value,
            } => {
                let p = format!("{path}.concept");
                let Pick::Done(pick) =
                    self.field(scope, field, Want::Concept, &format!("{p}.path"))?
                else {
                    return Ok(None);
                };
                let Pick::Done(id) = self.concept(&pick.fields, value, &format!("{p}.value"))?
                else {
                    return Ok(None);
                };
                let has_catalogue = self.session.reader.has_concept_catalog();
                let op = match op {
                    Some(ConceptOpIn::Is) => ConceptOp::Is,
                    Some(ConceptOpIn::DescendantOrSelfOf) => ConceptOp::DescendantOrSelfOf,
                    None if has_catalogue => ConceptOp::DescendantOrSelfOf,
                    None => ConceptOp::Is,
                };
                Some(Expr::Concept {
                    path: Self::alias(&pick),
                    op,
                    value: id,
                })
            }
            GExpr::HasLink {
                path: field,
                target,
            } => {
                let Pick::Done(pick) =
                    self.field(scope, field, Want::Link, &format!("{path}.has_link.path"))?
                else {
                    return Ok(None);
                };
                Some(Expr::HasLink {
                    path: pick.reference,
                    target: target.clone(),
                })
            }
            GExpr::HasValue { path: field } | GExpr::Missing { path: field } => {
                let missing = matches!(e, GExpr::Missing { .. });
                let tag = if missing { "missing" } else { "has_value" };
                // Any field: a field the tier excludes is refused here, in the
                // compiler's words, never reported as having no value.
                let Pick::Done(pick) =
                    self.field(scope, field, Want::Any, &format!("{path}.{tag}.path"))?
                else {
                    return Ok(None);
                };
                if let Some((m, f)) = pick
                    .fields
                    .iter()
                    .find(|(m, f)| self.session.models[*m].fields[*f].datatype == "semantic")
                {
                    let group = &self.session.models[*m].fields[*f];
                    return Err(format!(
                        "{path}.{tag}.path: '{}' is a grouping node and holds no value itself; name one of the fields beneath it",
                        group.reference
                    ));
                }
                let has = Expr::HasValue {
                    path: Self::alias(&pick),
                };
                Some(if missing {
                    Expr::Not(Box::new(has))
                } else {
                    has
                })
            }
            GExpr::Range {
                path: field,
                lo,
                hi,
                from,
                to,
                within,
            } => {
                let p = format!("{path}.range");
                let Pick::Done(pick) =
                    self.field(scope, field, Want::Range, &format!("{p}.path"))?
                else {
                    return Ok(None);
                };
                let alias = Self::alias(&pick);
                if within.is_some()
                    && (lo.is_some() || hi.is_some() || from.is_some() || to.is_some())
                {
                    return Err(format!("{p}: \"in\" stands for both ends; give it alone, or give \"from\" / \"to\""));
                }
                // The LOWER bound of the first value and the UPPER bound of the
                // last: "from 0812 to 0812" is the whole year.
                let (from, to) = (
                    from.as_ref().or(within.as_ref()),
                    to.as_ref().or(within.as_ref()),
                );
                let lo = match (lo, from) {
                    (Some(v), _) => *v,
                    (None, Some(raw)) => {
                        self.quantize(&pick.fields, &alias, raw, &format!("{p}.from"))?
                            .0
                    }
                    (None, None) => i64::MIN + 1,
                };
                let hi = match (hi, to) {
                    (Some(v), _) => *v,
                    (None, Some(raw)) => {
                        self.quantize(&pick.fields, &alias, raw, &format!("{p}.to"))?
                            .1
                    }
                    (None, None) => i64::MAX,
                };
                self.note_unindexed(&pick.fields);
                Some(Expr::Range {
                    path: alias,
                    lo,
                    hi,
                })
            }
            GExpr::Before { path: field, value } | GExpr::After { path: field, value } => {
                let before = matches!(e, GExpr::Before { .. });
                let p = format!("{path}.{}", if before { "before" } else { "after" });
                let Pick::Done(pick) =
                    self.field(scope, field, Want::Range, &format!("{p}.path"))?
                else {
                    return Ok(None);
                };
                let alias = Self::alias(&pick);
                let (lower, upper) =
                    self.quantize(&pick.fields, &alias, value, &format!("{p}.value"))?;
                self.note_unindexed(&pick.fields);
                // Wholly before: ends before the value begins. Wholly after:
                // begins after the value ends.
                Some(if before {
                    Expr::Before {
                        path: alias,
                        key: lower,
                    }
                } else {
                    Expr::After {
                        path: alias,
                        key: upper,
                    }
                })
            }
            GExpr::Bbox {
                path: field,
                min_lng,
                min_lat,
                max_lng,
                max_lat,
            }
            | GExpr::GridBox {
                path: field,
                min_lng,
                min_lat,
                max_lng,
                max_lat,
            } => {
                let grid = matches!(e, GExpr::GridBox { .. });
                let tag = if grid { "grid_box" } else { "bbox" };
                let Pick::Done(pick) =
                    self.field(scope, field, Want::Bbox, &format!("{path}.{tag}.path"))?
                else {
                    return Ok(None);
                };
                let (path, min_lng, min_lat, max_lng, max_lat) =
                    (Self::alias(&pick), *min_lng, *min_lat, *max_lng, *max_lat);
                Some(if grid {
                    Expr::GridBox {
                        path,
                        min_lng,
                        min_lat,
                        max_lng,
                        max_lat,
                    }
                } else {
                    Expr::Bbox {
                        path,
                        min_lng,
                        min_lat,
                        max_lng,
                        max_lat,
                    }
                })
            }
            GExpr::OnLink {
                path: field,
                model,
                r#where,
            } => {
                let p = format!("{path}.on_link");
                let Pick::Done(pick) =
                    self.field(scope, field, Want::Link, &format!("{p}.path"))?
                else {
                    return Ok(None);
                };
                let target = match model {
                    Some(slot) => {
                        let Pick::Done(t) = self.model(slot, &format!("{p}.model"))? else {
                            return Ok(None);
                        };
                        if !self.check_reach(&pick.fields, scope, &t, &format!("{p}.model")) {
                            return Ok(None);
                        }
                        t
                    }
                    None => {
                        // Left out: the field must reach exactly one model.
                        let (_, targets) = self.link_targets(&pick.fields);
                        let declared: Vec<String> = pick
                            .fields
                            .iter()
                            .flat_map(|(m, f)| {
                                self.session.models[*m].fields[*f].target_models.clone()
                            })
                            .collect();
                        let candidates = self.target_candidates(&targets, &declared);
                        let known: Vec<&CandidateOut> = candidates
                            .iter()
                            .filter(|c| self.session.model_index(&c.id).is_some())
                            .collect();
                        match known.len() {
                            1 => {
                                let m = self.session.model_index(&known[0].id).unwrap();
                                let model = &self.session.models[m];
                                self.log.names.insert(model.graph_id.clone(), json!(model.name));
                                self.log.resolved.push(ResolvedSlot {
                                    slot: format!("{p}.model"),
                                    guess: Vec::new(),
                                    id: model.graph_id.clone(),
                                    label: model.name.clone(),
                                    path: String::new(),
                                    matched: "the only model this field links to".into(),
                                    records: None,
                                });
                                ModelPick {
                                    models: vec![m],
                                    reference: ModelRef::Id(model.graph_id.clone()),
                                }
                            }
                            0 => {
                                return Err(format!(
                                    "{p}.model: {} has no links in this head and the model declares no target for it; say which model the hop goes to.",
                                    self.field_names(&pick.fields)
                                ))
                            }
                            _ => {
                                self.log.pending.push(
                                    SlotReport::new(&format!("{p}.model"), SlotStatus::Ambiguous)
                                        .note(format!(
                                            "{} links to several models; say which the hop goes to.",
                                            self.field_names(&pick.fields)
                                        ))
                                        .candidates(candidates),
                                );
                                return Ok(None);
                            }
                        }
                    }
                };
                let Some(inner) = self.expr(r#where, &target.models, &format!("{p}.where"))? else {
                    return Ok(None);
                };
                Some(Expr::OnLink {
                    path: pick.reference,
                    model: target.reference,
                    r#where: Box::new(inner),
                })
            }
            GExpr::OnBacklink {
                path: field,
                model,
                r#where,
            } => {
                let p = format!("{path}.on_backlink");
                let Pick::Done(source) = self.model(model, &format!("{p}.model"))? else {
                    return Ok(None);
                };
                let Pick::Done(pick) =
                    self.field(&source.models, field, Want::Link, &format!("{p}.path"))?
                else {
                    return Ok(None);
                };
                // The link must be able to arrive at a model in scope.
                if !pick.fields.is_empty() {
                    let (known, targets) = self.link_targets(&pick.fields);
                    let arrives = targets.contains_key(&None)
                        || scope.iter().any(|m| {
                            targets.contains_key(&Some(self.session.models[*m].graph_id.clone()))
                        });
                    if known && !arrives {
                        let declared: Vec<String> = Vec::new();
                        let here = scope
                            .iter()
                            .map(|m| self.session.models[*m].name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ");
                        let report = SlotReport::new(&format!("{p}.path"), SlotStatus::Unmatched)
                            .note(format!(
                                "no link through {} reaches {here} in this head, so this hop cannot match anything. What it does reach is listed.",
                                self.field_names(&pick.fields)
                            ))
                            .candidates(self.target_candidates(&targets, &declared));
                        self.log.pending.push(report);
                        return Ok(None);
                    }
                }
                let Some(inner) = self.expr(r#where, &source.models, &format!("{p}.where"))? else {
                    return Ok(None);
                };
                Some(Expr::OnBacklink {
                    path: pick.reference,
                    model: source.reference,
                    r#where: Box::new(inner),
                })
            }
            GExpr::Backlink { target } => Some(Expr::Backlink {
                target: target.clone(),
            }),
            GExpr::Resource { ids } => Some(Expr::Resource { ids: ids.clone() }),
            GExpr::Text {
                query,
                fields,
                mode,
            } => {
                self.log.text_used = true;
                if !self.session.reader.has_text_index() {
                    return Err(format!(
                        "{path}.text: this head has no text index, so a text condition cannot be answered (it would not be exhaustive to pretend otherwise). Filter on a field instead; `overview` says whether text search is available."
                    ));
                }
                // Alternative wordings (the form as written and its
                // dictionary form, say): any of them.
                let mut any: Vec<Expr> = query
                    .to_vec()
                    .into_iter()
                    .map(|q| Expr::Text {
                        query: q,
                        fields: fields.clone(),
                        mode: *mode,
                    })
                    .collect();
                match any.len() {
                    0 => return Err(format!("{path}.text: the query is empty")),
                    1 => any.pop(),
                    _ => Some(Expr::Any(any)),
                }
            }
        })
    }

    fn facet(
        &mut self,
        f: &GFacet,
        scope: &[usize],
        path: &str,
    ) -> Result<Option<FacetSpec>, String> {
        Ok(match f {
            GFacet::Model => Some(FacetSpec::Model),
            GFacet::Concept {
                field,
                limit,
                rollup,
                under,
            } => {
                let Pick::Done(pick) = self.field(
                    scope,
                    field,
                    Want::Concept,
                    &format!("{path}.concept.field"),
                )?
                else {
                    return Ok(None);
                };
                let under = match under {
                    Some(slot) => {
                        let Pick::Done(id) =
                            self.concept(&pick.fields, slot, &format!("{path}.concept.under"))?
                        else {
                            return Ok(None);
                        };
                        Some(id)
                    }
                    None => None,
                };
                let has_catalogue = self.session.reader.has_concept_catalog();
                Some(FacetSpec::Concept {
                    field: pick.reference,
                    limit: Some(limit.unwrap_or(20)),
                    rollup: rollup.unwrap_or(has_catalogue) && has_catalogue,
                    under,
                })
            }
            GFacet::Ordered { field, boundaries } => {
                let Pick::Done(pick) =
                    self.field(scope, field, Want::Range, &format!("{path}.ordered.field"))?
                else {
                    return Ok(None);
                };
                let alias = Self::alias(&pick);
                let mut keys = Vec::with_capacity(boundaries.len());
                for (i, b) in boundaries.iter().enumerate() {
                    keys.push(
                        self.quantize(
                            &pick.fields,
                            &alias,
                            b,
                            &format!("{path}.ordered.boundaries[{i}]"),
                        )?
                        .0,
                    );
                }
                self.note_unindexed(&pick.fields);
                Some(FacetSpec::Ordered {
                    field: pick.reference,
                    boundaries: keys,
                })
            }
            GFacet::Link { field, limit } => {
                let Pick::Done(pick) =
                    self.field(scope, field, Want::Link, &format!("{path}.link.field"))?
                else {
                    return Ok(None);
                };
                Some(FacetSpec::Link {
                    field: pick.reference,
                    limit: Some(limit.unwrap_or(20)),
                })
            }
        })
    }

    /// Resolve a whole request. `None` = slots are pending (see the log).
    pub fn request(&mut self, req: &QueryRequest) -> Result<Option<Plan>, String> {
        let Pick::Done(model) = self.model(&req.model, "model")? else {
            if req.r#where.is_some() || !req.facets.is_empty() {
                self.log.notes.push(
                    "the other slots were not checked: they depend on which model is meant.".into(),
                );
            }
            return Ok(None);
        };
        let mut pending = false;
        let mut filter = match &req.r#where {
            Some(e) => match self.expr(e, &model.models, "where")? {
                Some(x) => Some(x),
                None => {
                    pending = true;
                    None
                }
            },
            None => None,
        };
        if let Some(text) = &req.text {
            let t = GExpr::Text {
                query: text.clone(),
                fields: Vec::new(),
                mode: Default::default(),
            };
            if let Some(t) = self.expr(&t, &model.models, "request")? {
                filter = Some(match filter {
                    Some(Expr::All(mut parts)) => {
                        parts.push(t);
                        Expr::All(parts)
                    }
                    Some(other) => Expr::All(vec![other, t]),
                    None => t,
                });
            }
        }
        let mut facets = Vec::with_capacity(req.facets.len());
        for (i, f) in req.facets.iter().enumerate() {
            match self.facet(f, &model.models, &format!("facets[{i}]"))? {
                Some(spec) => facets.push(spec),
                None => pending = true,
            }
        }
        if pending || !self.log.pending.is_empty() {
            return Ok(None);
        }
        Ok(Some(Plan {
            query: Query {
                model: model.reference,
                r#where: filter,
                measures: vec![Measure::CountRecords],
                limit: None,
            },
            models: model.models,
            facets,
        }))
    }
}
