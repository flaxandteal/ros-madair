// SPDX-License-Identifier: AGPL-3.0-or-later
//! `browse` by description: `{"describe": "<free text>"}` lists the concepts
//! and fields NEAREST the text instead of walking one level.
//!
//! | arguments | lists |
//! |---|---|
//! | `model`, `field`, `describe` | the nearest terms of that field's vocabulary (declared ∪ observed), with record counts |
//! | `model`, `describe` | the nearest fields of that model |
//! | `describe` | the nearest terms of the whole vocabulary (no counts) and the nearest fields of every model |
//!
//! Each entry says which evidence found it (`match`): `lexical`,
//! `label-vector` or `note-vector` with the semantic channel
//! ([`crate::semantic`]); `lexical` or `note-bm25` without it. Nothing is
//! resolved: the caller picks an id. Scope and the tier's field cut apply as
//! everywhere else.

use serde_json::{json, Map, Value};

use crate::fields::{field_candidate, field_index, resolve_model_with, Want};
use crate::request::BrowseRequest;
use crate::resolve::{concept_candidate, Resolver};
use crate::session::Session;
use crate::slots::{CandidateOut, Pick};

/// Entries listed when `limit` is not given, and at most.
pub const DEFAULT_NEAREST: usize = 20;
pub const MAX_NEAREST: usize = 50;

fn needs_choice(s: &Session, resolver: &Resolver) -> Value {
    let mut out = Map::new();
    out.insert("status".into(), json!("needs_choice"));
    out.insert(
        "needs_choice".into(),
        Value::Array(resolver.log.pending.iter().map(|p| p.to_json()).collect()),
    );
    out.insert("semantic".into(), s.semantic.status_json());
    out.insert("source".into(), s.source(false));
    Value::Object(out)
}

fn with_match(mut c: CandidateOut, reason: &str) -> Value {
    c.extra.insert("match".into(), json!(reason));
    c.to_json()
}

/// The fields of `scope` nearest `text`.
fn nearest_fields(s: &Session, scope: &[usize], text: &str, limit: usize) -> Vec<Value> {
    let (index, owner) = field_index(&s.models, scope);
    let allowed = |i: usize| {
        owner[i].is_some_and(|(m, f)| {
            let field = &s.models[m].fields[f];
            field.datatype != "semantic" && s.denied(field).is_none()
        })
    };
    let vectors = s.semantic.index_vectors(&index, false);
    s.semantic
        .nearest(&index, vectors.as_deref(), text, &s.params, &allowed, limit)
        .into_iter()
        .filter_map(|(c, how)| {
            let (m, f) = owner[c.item]?;
            // Always say which model: the list may span several.
            let mut out = field_candidate(&s.models, scope, m, f, "");
            out.extra.insert("model".into(), json!(s.models[m].name));
            // As `browse` marks it: only what `remember` would refuse.
            if let (true, Some(why)) = (
                s.memory.is_some(),
                crate::memory::unwritable(&s.models[m].fields[f].datatype),
            ) {
                out.extra.insert("writable".into(), json!(false));
                out.extra.insert("not_writable_because".into(), json!(why));
            }
            Some(with_match(out, how))
        })
        .collect()
}

pub fn browse_describe(s: &Session, req: &BrowseRequest, text: &str) -> Result<Value, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("browse: \"describe\" is empty".into());
    }
    if req.concept.is_some() {
        return Err("browse: give \"describe\" (the nearest terms) or \"concept\" (the terms beneath one), not both".into());
    }
    let limit = (req.limit.map(|l| l as usize).unwrap_or(DEFAULT_NEAREST)).clamp(1, MAX_NEAREST);
    let mut resolver = Resolver::new(s);
    let mut out = Map::new();
    out.insert("describe".into(), json!(text));
    match (&req.model, &req.field) {
        (None, Some(_)) => return Err("browse: \"field\" needs \"model\"".into()),
        (Some(model_slot), Some(field_slot)) => {
            let picked = resolve_model_with(
                &s.models,
                model_slot,
                "model",
                &s.params,
                &s.expansion,
                Some(&s.semantic),
                &mut resolver.log,
            )
            .and_then(|p| s.refuse_excluded(p))?;
            let Pick::Done(model) = picked else {
                return Ok(needs_choice(s, &resolver));
            };
            let Pick::Done(field) =
                resolver.field(&model.models, field_slot, Want::Concept, "field")?
            else {
                return Ok(needs_choice(s, &resolver));
            };
            let scope = s.scope(&field.fields)?;
            let vectors = s.semantic.index_vectors(&scope.index, true);
            let found = s.semantic.nearest(
                &scope.index,
                vectors.as_deref(),
                text,
                &s.params,
                &|i| scope.in_scope(i),
                limit,
            );
            out.insert(
                "field".into(),
                json!(field
                    .fields
                    .iter()
                    .map(|(m, f)| format!(
                        "{}.{}",
                        s.models[*m].name, s.models[*m].fields[*f].reference
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")),
            );
            out.insert(
                "concepts".into(),
                Value::Array(
                    found
                        .iter()
                        .map(|(c, how)| with_match(concept_candidate(&scope, c.item, ""), how))
                        .collect(),
                ),
            );
        }
        (Some(model_slot), None) => {
            let picked = resolve_model_with(
                &s.models,
                model_slot,
                "model",
                &s.params,
                &s.expansion,
                Some(&s.semantic),
                &mut resolver.log,
            )
            .and_then(|p| s.refuse_excluded(p))?;
            let Pick::Done(model) = picked else {
                return Ok(needs_choice(s, &resolver));
            };
            out.insert(
                "model".into(),
                json!(model
                    .models
                    .iter()
                    .map(|m| s.models[*m].name.clone())
                    .collect::<Vec<_>>()),
            );
            out.insert(
                "fields".into(),
                Value::Array(nearest_fields(s, &model.models, text, limit)),
            );
        }
        (None, None) => {
            let vocab = s.vocab()?;
            let vectors = s.semantic.index_vectors(&vocab.index, true);
            let found = s.semantic.nearest(
                &vocab.index,
                vectors.as_deref(),
                text,
                &s.params,
                &|_| true,
                limit,
            );
            out.insert(
                "concepts".into(),
                Value::Array(
                    found
                        .iter()
                        .map(|(c, how)| {
                            with_match(
                                CandidateOut {
                                    id: vocab.index.item(c.item).id.clone(),
                                    label: vocab.index.label(c.item).to_string(),
                                    path: vocab.index.path_string(c.item),
                                    ..Default::default()
                                },
                                how,
                            )
                        })
                        .collect(),
                ),
            );
            let all: Vec<usize> = (0..s.models.len()).collect();
            out.insert(
                "fields".into(),
                Value::Array(nearest_fields(s, &all, text, limit)),
            );
            out.insert(
                "counts".into(),
                json!("none without a field: give \"model\" and \"field\" to rank within one field's vocabulary and see how many records use each term"),
            );
        }
    }
    out.insert(
        "note".into(),
        json!("nearest first; \"match\" says which evidence found each. Nothing is resolved here: pass the id you choose."),
    );
    // With a similarity floor the lists hold only what is near, and may be empty.
    if s.semantic.is_active() && !s.semantic.floor.is_none() {
        let listed = |k: &str| {
            out.get(k)
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty())
        };
        let floor = s.semantic.floor;
        out.insert(
            "nothing_close".into(),
            json!(!listed("concepts") && !listed("fields")),
        );
        out.insert(
            "floor".into(),
            json!(format!(
                "only what is near is listed (label similarity {:.2}, note similarity {:.2}, spelling {:.2} or more); an empty list means nothing is close to this description, not that the nearest were hidden by a limit",
                floor.label, floor.note, floor.lexical
            )),
        );
    }
    if !resolver.log.notes.is_empty() {
        out.insert("notes".into(), json!(resolver.log.notes));
    }
    out.insert("semantic".into(), s.semantic.status_json());
    out.insert("source".into(), s.source(false));
    Ok(Value::Object(out))
}
