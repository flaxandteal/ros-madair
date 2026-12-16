// SPDX-License-Identifier: AGPL-3.0-or-later
//! What a resolution must not leave unsaid.
//!
//! - [`alternatives`]: a guess given as a list resolved through ONE of its
//!   names. The answer says which, which of the others match nothing on their
//!   own, and which would on their own have meant something else.
//! - [`relate`]: candidates offered for a choice where one is a broader term of
//!   another say so, since choosing the broader one includes the narrower.

use ros_madair_resolve::{
    decide_ranked, ranked, score, Candidate, Guess, Index, IndexVectors, Params, Scores, Status,
};
use serde_json::{json, Map, Value};

use crate::semantic::SemanticState;
use crate::session::Scope;
use crate::slots::{Log, SlotReport, CANDIDATE_CAP};

/// How many candidates an alternative that is ambiguous on its own lists.
const AMBIGUOUS_SHOWN: usize = 3;

/// Record, for the slot at `slot`, what each name of a several-name guess does
/// when it is the only name given (same hints, same scope, same evidence):
///
/// - `used`: the name the resolution went through;
/// - `no_match`: names that match nothing well enough on their own;
/// - `other_match`: names that on their own resolve to a DIFFERENT candidate
///   (given in full), or are ambiguous (`ambiguous`: the first few tied).
///
/// A name in none of the three resolves to the same candidate as `used`.
/// Nothing is recorded for a one-name guess.
///
/// Each name goes through the SAME decision the slot itself went through
/// ([`SemanticState::resolve_alone`]): with the semantic channel (`semantic`,
/// and the `vectors` of `index`) a name alone resolves only where spelling
/// alone resolves it too, so "would have meant X" is never something a vector
/// granted. `params` are the session's lexical parameters.
#[allow(clippy::too_many_arguments)]
pub fn alternatives(
    log: &mut Log,
    slot: &str,
    names: &[String],
    hints: &[String],
    winner: &Candidate,
    index: &Index,
    params: &Params,
    semantic: Option<&SemanticState>,
    vectors: Option<&IndexVectors>,
    in_scope: &dyn Fn(usize) -> bool,
    adjust: &dyn Fn(&mut Scores),
    brief: &dyn Fn(usize) -> Value,
) {
    if names.len() < 2 {
        return;
    }
    let mut no_match: Vec<&str> = Vec::new();
    let mut other: Vec<Value> = Vec::new();
    for (i, name) in names.iter().enumerate() {
        if i == winner.alternative {
            continue;
        }
        let mut guess = Guess::any([name.clone()]);
        for h in hints {
            guess = guess.under(h.clone());
        }
        let outcome = match semantic {
            Some(s) => s.resolve_alone(
                index,
                vectors,
                &guess,
                params,
                in_scope,
                adjust,
                CANDIDATE_CAP,
            ),
            None => {
                let mut scores = score(index, &guess, params);
                adjust(&mut scores);
                decide_ranked(&ranked(index, &scores, in_scope), params, CANDIDATE_CAP)
            }
        };
        match outcome.status {
            Status::Unmatched => no_match.push(name),
            Status::Resolved if outcome.candidates[0].item == winner.item => {}
            Status::Resolved => {
                let mut o = Map::new();
                o.insert("guess".into(), json!(name));
                if let Value::Object(b) = brief(outcome.candidates[0].item) {
                    o.extend(b);
                }
                other.push(Value::Object(o));
            }
            Status::Ambiguous => {
                let mut o = Map::new();
                o.insert("guess".into(), json!(name));
                o.insert(
                    "ambiguous".into(),
                    Value::Array(
                        outcome
                            .candidates
                            .iter()
                            .take(AMBIGUOUS_SHOWN)
                            .map(|c| brief(c.item))
                            .collect(),
                    ),
                );
                if outcome.candidates.len() > AMBIGUOUS_SHOWN {
                    o.insert(
                        "more".into(),
                        json!(outcome.candidates.len() - AMBIGUOUS_SHOWN),
                    );
                }
                other.push(Value::Object(o));
            }
        }
    }
    let mut o = Map::new();
    if let Some(used) = names.get(winner.alternative) {
        o.insert("used".into(), json!(used));
    }
    if !no_match.is_empty() {
        o.insert("no_match".into(), json!(no_match));
    }
    if !other.is_empty() {
        o.insert("other_match".into(), Value::Array(other));
    }
    log.alternatives.insert(slot.to_string(), Value::Object(o));
}

/// Mark, among the concept candidates of `report`, each one that is a broader
/// term of another (`contains`: the narrower candidates' ids) and each that is
/// a narrower term of another (`within`), and say what that means.
pub fn relate(scope: &Scope, report: &mut SlotReport) {
    let at: Vec<Option<usize>> = report
        .candidates
        .iter()
        .map(|c| scope.index.position(&c.id))
        .collect();
    let n = at.len();
    let mut contains: Vec<Vec<String>> = vec![Vec::new(); n];
    let mut within: Vec<Vec<String>> = vec![Vec::new(); n];
    for a in 0..n {
        for b in 0..n {
            let (Some(ia), Some(ib)) = (at[a], at[b]) else {
                continue;
            };
            if a != b
                && ia != ib
                && scope
                    .index
                    .ancestors(ib)
                    .iter()
                    .any(|x| x.item as usize == ia)
            {
                contains[a].push(report.candidates[b].id.clone());
                within[b].push(report.candidates[a].id.clone());
            }
        }
    }
    if contains.iter().all(Vec::is_empty) {
        return;
    }
    for (i, c) in report.candidates.iter_mut().enumerate() {
        if !contains[i].is_empty() {
            c.extra.insert("contains".into(), json!(contains[i]));
        }
        if !within[i].is_empty() {
            c.extra.insert("within".into(), json!(within[i]));
        }
    }
    report.notes.push(
        "Some candidates are broader terms of others (\"contains\" / \"within\" give the ids): choosing a broader one also matches the records of the narrower ones, unless \"op\" is \"is\"."
            .into(),
    );
}
