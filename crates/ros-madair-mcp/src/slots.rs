// SPDX-License-Identifier: AGPL-3.0-or-later
//! What resolution reports: a slot that needs the caller's choice, or how a
//! guess was resolved.

use serde_json::{json, Map, Value};

/// How many candidates an `ambiguous` or `unmatched` slot lists at most. Sized
/// for recall: the caller is a model that can read twenty lines and choose.
pub const CANDIDATE_CAP: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotStatus {
    /// Two or more candidates tie exactly. All are listed; none was picked.
    Ambiguous,
    /// Nothing matched well enough. The nearest candidates in scope are listed.
    Unmatched,
    /// A description was matched against scope notes. Never resolved outright:
    /// the list is for the caller to choose from.
    Described,
}

impl SlotStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            SlotStatus::Ambiguous => "ambiguous",
            SlotStatus::Unmatched => "unmatched",
            SlotStatus::Described => "described",
        }
    }
}

/// One candidate offered for a slot.
#[derive(Debug, Clone, Default)]
pub struct CandidateOut {
    /// What to pass back as the exact reference.
    pub id: String,
    pub label: String,
    /// `A > B > C`, root first.
    pub path: String,
    /// Which evidence found it (label kind, which alternative, property).
    pub matched: String,
    /// Concepts: records of the field's model carrying it or a narrower term.
    pub records: Option<u64>,
    /// Concepts: `declared`, `observed` or `declared+observed`.
    pub in_scope: Option<String>,
    /// Anything else worth a key (`datatype`, `model`, `links`).
    pub extra: Map<String, Value>,
}

/// A long path with its middle elided: the root, then the last three steps.
/// The root says which vocabulary or model; the tail says which sense.
pub fn short_path(path: &str) -> String {
    let parts: Vec<&str> = path.split(" > ").collect();
    if parts.len() <= 5 {
        return path.to_string();
    }
    format!(
        "{} > … > {}",
        parts[0],
        parts[parts.len() - 3..].join(" > ")
    )
}

impl CandidateOut {
    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("id".into(), json!(self.id));
        if !self.label.is_empty() && self.label != self.id {
            o.insert("label".into(), json!(self.label));
        }
        if !self.path.is_empty() && self.path != self.label {
            o.insert("path".into(), json!(short_path(&self.path)));
        }
        if !self.matched.is_empty() {
            o.insert("matched".into(), json!(self.matched));
        }
        if let Some(r) = self.records {
            o.insert("records".into(), json!(r));
        }
        if let Some(s) = &self.in_scope {
            o.insert("in_scope".into(), json!(s));
        }
        for (k, v) in &self.extra {
            o.insert(k.clone(), v.clone());
        }
        Value::Object(o)
    }
}

/// A slot the caller has to settle before the query can run.
#[derive(Debug, Clone)]
pub struct SlotReport {
    /// Where in the request, e.g. `where.concept.value`.
    pub slot: String,
    pub guess: Vec<String>,
    pub under: Vec<String>,
    pub status: SlotStatus,
    pub candidates: Vec<CandidateOut>,
    /// Candidates beyond the cap.
    pub more: usize,
    pub notes: Vec<String>,
}

impl SlotReport {
    pub fn new(slot: &str, status: SlotStatus) -> Self {
        SlotReport {
            slot: slot.to_string(),
            guess: Vec::new(),
            under: Vec::new(),
            status,
            candidates: Vec::new(),
            more: 0,
            notes: Vec::new(),
        }
    }

    pub fn guess(mut self, names: &[String], hints: &[String]) -> Self {
        self.guess = names.to_vec();
        self.under = hints.to_vec();
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    /// Set the candidates, keeping at most [`CANDIDATE_CAP`].
    pub fn candidates(mut self, mut all: Vec<CandidateOut>) -> Self {
        if all.len() > CANDIDATE_CAP {
            self.more = all.len() - CANDIDATE_CAP;
            all.truncate(CANDIDATE_CAP);
        }
        self.candidates = all;
        self
    }

    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("slot".into(), json!(self.slot));
        match self.guess.len() {
            0 => {}
            1 => {
                o.insert("guess".into(), json!(self.guess[0]));
            }
            _ => {
                o.insert("guess".into(), json!(self.guess));
            }
        }
        match self.under.len() {
            0 => {}
            1 => {
                o.insert("under".into(), json!(self.under[0]));
            }
            _ => {
                o.insert("under".into(), json!(self.under));
            }
        }
        o.insert("status".into(), json!(self.status.as_str()));
        o.insert(
            "candidates".into(),
            Value::Array(self.candidates.iter().map(CandidateOut::to_json).collect()),
        );
        if self.more > 0 {
            o.insert("more".into(), json!(self.more));
        }
        if !self.notes.is_empty() {
            o.insert("note".into(), json!(self.notes.join(" ")));
        }
        Value::Object(o)
    }
}

/// How one guess was resolved, echoed in `resolved_as.slots`.
#[derive(Debug, Clone)]
pub struct ResolvedSlot {
    pub slot: String,
    pub guess: Vec<String>,
    pub id: String,
    pub label: String,
    pub path: String,
    pub matched: String,
    pub records: Option<u64>,
}

impl ResolvedSlot {
    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("slot".into(), json!(self.slot));
        if self.guess.len() == 1 {
            o.insert("guess".into(), json!(self.guess[0]));
        } else if !self.guess.is_empty() {
            o.insert("guess".into(), json!(self.guess));
        }
        o.insert("id".into(), json!(self.id));
        if !self.label.is_empty() && self.label != self.id {
            o.insert("label".into(), json!(self.label));
        }
        if !self.path.is_empty() && self.path != self.label {
            o.insert("path".into(), json!(short_path(&self.path)));
        }
        if !self.matched.is_empty() {
            o.insert("matched".into(), json!(self.matched));
        }
        if let Some(r) = self.records {
            o.insert("records".into(), json!(r));
        }
        Value::Object(o)
    }
}

/// What resolving a request accumulated.
#[derive(Debug, Default)]
pub struct Log {
    pub resolved: Vec<ResolvedSlot>,
    pub pending: Vec<SlotReport>,
    pub notes: Vec<String>,
    /// `(model, field)` of every dated field a condition or ordered facet of
    /// the query touches, for flagging results whose value is qualified.
    pub dated: Vec<(usize, usize)>,
    /// id → display name, for every id in the resolved query.
    pub names: Map<String, Value>,
    pub text_used: bool,
    /// Slot path → what the other names of a several-name guess do on their
    /// own (`used`, `no_match`, `other_match`); see `explain::alternatives`.
    pub alternatives: Map<String, Value>,
    /// Slot path → more keys for a resolved slot (a resolved term's `broader`
    /// term and `narrower` count; see `Resolver::concept`).
    pub extras: Map<String, Value>,
}

impl Log {
    /// The resolved slots, each with what is known of its alternatives.
    pub fn resolved_json(&self) -> Vec<Value> {
        self.resolved
            .iter()
            .map(|r| {
                let mut v = r.to_json();
                for more in [&self.extras, &self.alternatives] {
                    if let (Some(o), Some(Value::Object(m))) =
                        (v.as_object_mut(), more.get(&r.slot))
                    {
                        o.extend(m.clone());
                    }
                }
                v
            })
            .collect()
    }
}

/// A slot's outcome: settled, or reported in the log as pending.
pub enum Pick<T> {
    Done(T),
    Pending,
}
