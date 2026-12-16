// SPDX-License-Identifier: AGPL-3.0-or-later
//! The **semantic channel** of resolution: an embedding model the server was
//! given, and the layers' stored term vectors (`terms_vectors.parquet`).
//!
//! Both are needed. With no model, or no layer whose vectors are in the
//! model's space, the channel is ABSENT: every guess is matched by spelling
//! exactly as before, and answers that list candidates say so
//! ([`SemanticState::status_json`]).
//!
//! What the channel does, and does not:
//!
//! - it changes the ORDER of candidates: a name is scored
//!   `α · lexical + (1 − α) · vector` on the leaf, hierarchy and scope applied
//!   as ever (`ros_madair_resolve::score_with`);
//! - it fills the list an unmatched guess comes back with: nearest labels and
//!   nearest scope notes, merged by rank, each candidate saying which evidence
//!   found it (`"match": "lexical" | "label-vector" | "note-vector"`);
//! - it can WITHHOLD a resolution: when the blended ranking and spelling
//!   alone point at different candidates, the slot comes back as a question
//!   with both ([`SemanticState::decide`]);
//! - it says NOTHING CLOSE when that is the case: a candidate found by meaning
//!   is offered only above the model's similarity floor, one found by spelling
//!   only above the lexical floor, and a lookalike of a word the model had to
//!   spell out (`perspex` → perspiration) is not taken for a match by meaning
//!   ([`SemanticState::offers`], `ros_madair_resolve::Floor`). A list of the
//!   nearest twenty whatever their distance is not a shortlist;
//! - it NEVER grants one. A guess resolves only with lexical evidence of at
//!   least `Params::accept` on the candidate that spelling alone would also
//!   have resolved to. A lexical tie stays a tie; a candidate found by vector
//!   alone is offered, not taken.
//!
//! Why: `docs/design/term-vectors.md`, "What a vector match licenses", with
//! the counts from `bench/terms/results/vectors.md`.
//!
//! The model lives here, with the caller; the arithmetic is
//! `ros_madair_resolve::vector`, which holds no model.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use ros_madair_duck::{DuckReader, LayerVectorStatus, LayerVectors, TermVectors};
use ros_madair_format::term_vectors::Embedder;
use ros_madair_resolve::{
    describe_by_vector, is_description_like, query_texts, score, score_with, shortlist, sift,
    sift_notes, subword_artefact, Candidate, Evidence, Floor, Guess, Index, IndexVectors, Offer,
    Params, QueryVectors, Scores, Semantic, Shortlist, Withheld,
};
use serde_json::{json, Value};

/// The router's threshold on the best name candidate's lexical evidence (the
/// spike's tuned value for its hybrid with alternative labels).
pub const ROUTER_TAU: f32 = 0.8;

/// Query vectors kept per session before the cache is dropped and refilled.
const QUERY_CACHE_CAP: usize = 4096;

/// The semantic channel of one session.
pub struct SemanticState {
    embedder: Option<Box<dyn Embedder>>,
    vectors: Option<TermVectors>,
    layers: Vec<LayerVectors>,
    /// Why the channel is absent, when it is.
    absent: Option<String>,
    /// The parameters names are scored with when the channel is present.
    pub params: Params,
    /// The least evidence a candidate needs to be offered. [`Floor::NONE`]
    /// when the channel is absent, or the model has no calibrated floor.
    pub floor: Floor,
    /// How the model's tokenizer cuts a text into word pieces, per text.
    #[allow(clippy::type_complexity)]
    pieces: RefCell<HashMap<String, Option<Rc<Vec<Vec<String>>>>>>,
    /// Stored vectors matched to a long-lived index, by the index's address.
    index_cache: RefCell<HashMap<usize, Rc<IndexVectors>>>,
    label_queries: RefCell<HashMap<String, Vec<f32>>>,
    note_queries: RefCell<HashMap<String, Vec<f32>>>,
}

impl SemanticState {
    /// No channel, for the stated reason.
    pub fn absent(reason: impl Into<String>) -> Self {
        SemanticState {
            embedder: None,
            vectors: None,
            layers: Vec::new(),
            absent: Some(reason.into()),
            params: Params::hybrid(),
            floor: Floor::NONE,
            pieces: RefCell::new(HashMap::new()),
            index_cache: RefCell::new(HashMap::new()),
            label_queries: RefCell::new(HashMap::new()),
            note_queries: RefCell::new(HashMap::new()),
        }
    }

    /// The state of a server that was given no model.
    pub fn not_configured() -> Self {
        Self::absent(if cfg!(feature = "vectors") {
            "no embedding model configured (--vectors-model)"
        } else {
            "this server was built without the `vectors` feature"
        })
    }

    /// Pair `embedder` with the layers' vectors that are in ITS space. A layer
    /// embedded with another model is ignored and reported; if no layer is
    /// left the channel is absent, with the reasons.
    pub fn enable(reader: &DuckReader, embedder: Box<dyn Embedder>) -> Result<Self, String> {
        let load = reader
            .term_vectors(Some(embedder.space()))
            .map_err(|e| e.to_string())?;
        let mut state = Self::absent("");
        state.layers = load.layers;
        match load.vectors {
            Some(v) => {
                state.absent = None;
                // The supplier's own floors, else the ones measured for the
                // model; a model nobody measured has none.
                state.floor = embedder
                    .floors()
                    .map(|(label, note)| Floor::new(label, note))
                    .or_else(|| Floor::for_model(&v.space.model))
                    .unwrap_or(Floor::NONE);
                state.vectors = Some(v);
                state.embedder = Some(embedder);
            }
            None => {
                let ignored: Vec<String> = state
                    .layers
                    .iter()
                    .filter_map(|l| match &l.status {
                        LayerVectorStatus::Ignored { reason } => {
                            Some(format!("layer {}: {reason}", l.layer))
                        }
                        _ => None,
                    })
                    .collect();
                state.absent = Some(if ignored.is_empty() {
                    format!(
                        "no layer carries term vectors (terms_vectors.parquet) for model '{}'",
                        embedder.space().model
                    )
                } else {
                    format!(
                        "no layer's term vectors are usable with model '{}' ({})",
                        embedder.space().model,
                        ignored.join("; ")
                    )
                });
            }
        }
        Ok(state)
    }

    pub fn is_active(&self) -> bool {
        self.embedder.is_some() && self.vectors.is_some()
    }

    /// What an answer says about the channel: the model and how many strings
    /// have vectors, any layer whose vectors were ignored and why, or that the
    /// channel is absent and why.
    pub fn status_json(&self) -> Value {
        let ignored: Vec<Value> = self
            .layers
            .iter()
            .filter_map(|l| match &l.status {
                LayerVectorStatus::Ignored { reason } => {
                    Some(json!({"layer": l.layer, "reason": reason}))
                }
                _ => None,
            })
            .collect();
        match (&self.vectors, &self.absent) {
            (Some(v), None) => {
                let mut o = json!({
                    "model": v.space.model,
                    "label_vectors": v.labels(),
                    "note_vectors": v.notes(),
                    "note": "candidates are ranked by spelling and by meaning; \"match\" says which found each. A guess is only ever RESOLVED on its spelling.",
                });
                o["floor"] = if self.floor.is_none() {
                    json!("none: no similarity floor is calibrated for this model, so a list is the nearest whatever their distance")
                } else {
                    json!({
                        "label": self.floor.label,
                        "note": self.floor.note,
                        "lexical": self.floor.lexical,
                        "meaning": "a candidate is listed only when its similarity reaches the floor for the evidence that found it; with none above it the answer is that nothing is close",
                    })
                };
                if !ignored.is_empty() {
                    o["ignored_layers"] = Value::Array(ignored);
                    o["ignored_note"] = json!("vectors of different models are never compared: these layers' strings are matched by spelling only");
                }
                o
            }
            _ => json!(format!(
                "absent: {}. Names are matched by spelling only.",
                self.absent.as_deref().unwrap_or("not configured")
            )),
        }
    }

    /// The stored vectors for the strings of `index`. `keep` caches the result
    /// by the index's address: pass it only for an index that lives as long as
    /// the session (the vocabulary, a field's scope), never for a temporary.
    pub fn index_vectors(&self, index: &Index, keep: bool) -> Option<Rc<IndexVectors>> {
        let vectors = self.vectors.as_ref()?;
        let key = index as *const Index as usize;
        if keep {
            if let Some(v) = self.index_cache.borrow().get(&key) {
                return Some(v.clone());
            }
        }
        let built = Rc::new(IndexVectors::build(
            index,
            vectors.space.dim,
            &|s| vectors.label(s),
            &|s| vectors.note(s),
        ));
        if keep {
            self.index_cache.borrow_mut().insert(key, built.clone());
        }
        Some(built)
    }

    /// Embed what is not cached yet. `note` picks the channel (and its prefix).
    fn embed(&self, texts: &[String], note: bool) -> Result<(), String> {
        let Some(embedder) = self.embedder.as_ref() else {
            return Ok(());
        };
        let cache = if note {
            &self.note_queries
        } else {
            &self.label_queries
        };
        let missing: Vec<&String> = {
            let have = cache.borrow();
            let mut m: Vec<&String> = texts.iter().filter(|t| !have.contains_key(*t)).collect();
            m.sort();
            m.dedup();
            m
        };
        if missing.is_empty() {
            return Ok(());
        }
        let space = embedder.space();
        let prefix = if note {
            &space.query_prefix_note
        } else {
            &space.query_prefix_label
        };
        let inputs: Vec<String> = missing.iter().map(|t| format!("{prefix}{t}")).collect();
        let refs: Vec<&str> = inputs.iter().map(String::as_str).collect();
        let out = embedder.embed(&refs)?;
        let mut have = cache.borrow_mut();
        if have.len() + out.len() > QUERY_CACHE_CAP {
            have.clear();
        }
        for (t, v) in missing.into_iter().zip(out) {
            have.insert(t.clone(), v);
        }
        Ok(())
    }

    /// Score `guess` against `index`: blended when the channel is present and
    /// `vectors` are given, lexical otherwise (and on an embedding failure,
    /// which is logged, not fatal). Returns the scores and the parameters they
    /// were made with, which are the ones to decide with.
    pub fn score(
        &self,
        index: &Index,
        vectors: Option<&IndexVectors>,
        guess: &Guess,
        lexical: &Params,
    ) -> (Scores, Params) {
        let (true, Some(iv)) = (self.is_active(), vectors) else {
            return (score(index, guess, lexical), *lexical);
        };
        let texts = query_texts(index, guess);
        if let Err(e) = self.embed(&texts, false) {
            eprintln!("ros-madair-mcp: embedding failed ({e}); matching by spelling only");
            return (score(index, guess, lexical), *lexical);
        }
        let mut queries = QueryVectors::new();
        {
            let have = self.label_queries.borrow();
            for t in texts {
                if let Some(v) = have.get(&t) {
                    queries.insert_label(t, v.clone());
                }
            }
        }
        let semantic = Semantic {
            vectors: iv,
            queries: &queries,
        };
        // The session's own accept threshold and tie rule; the spike's blend.
        let params = Params {
            accept: lexical.accept,
            context_floor: lexical.context_floor,
            decay: lexical.decay,
            ..self.params
        };
        (score_with(index, guess, &params, Some(&semantic)), params)
    }

    /// The candidates in scope nearest `texts` (alternatives for one thing) by
    /// NOTE vector, best first; a candidate keeps its best over the texts.
    /// Empty when the channel is absent.
    pub fn notes(
        &self,
        index: &Index,
        vectors: Option<&IndexVectors>,
        texts: &[String],
        in_scope: &dyn Fn(usize) -> bool,
        limit: usize,
    ) -> Vec<Candidate> {
        let (true, Some(iv)) = (self.is_active(), vectors) else {
            return Vec::new();
        };
        if let Err(e) = self.embed(texts, true) {
            eprintln!("ros-madair-mcp: embedding failed ({e}); no note channel for this guess");
            return Vec::new();
        }
        let have = self.note_queries.borrow();
        let mut best: HashMap<usize, Candidate> = HashMap::new();
        for (t, text) in texts.iter().enumerate() {
            let Some(q) = have.get(text) else { continue };
            for mut c in describe_by_vector(index, iv, q, in_scope, limit) {
                c.alternative = t;
                match best.get(&c.item) {
                    Some(b) if b.score >= c.score => {}
                    _ => {
                        best.insert(c.item, c);
                    }
                }
            }
        }
        let mut out: Vec<Candidate> = best.into_values().collect();
        out.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.item.cmp(&b.item))
        });
        out.truncate(limit);
        out
    }

    /// The model's word pieces for `text`, kept for the session.
    fn pieces(&self, text: &str) -> Option<Rc<Vec<Vec<String>>>> {
        if let Some(p) = self.pieces.borrow().get(text) {
            return p.clone();
        }
        let p = self.embedder.as_ref()?.pieces(text).map(Rc::new);
        let mut have = self.pieces.borrow_mut();
        if have.len() >= QUERY_CACHE_CAP {
            have.clear();
        }
        have.insert(text.to_string(), p.clone());
        p
    }

    /// Whether candidate `c`'s vector similarity to the guess is a subword
    /// artefact (`ros_madair_resolve::subword_artefact`): the label that
    /// matched (its display label, for a note) accounts for the guess by
    /// shared pieces of a word the tokenizer had to cut up. `false` when the
    /// supplier cannot say how it cuts a text.
    fn artefact(&self, index: &Index, texts: &[String], c: &Candidate) -> bool {
        let Some(guess) = texts.get(c.alternative).or(texts.first()) else {
            return false;
        };
        let label = c
            .via
            .and_then(|v| index.item(c.item).labels.get(v))
            .map(|l| l.text.as_str())
            .unwrap_or_else(|| index.label(c.item));
        match (self.pieces(guess), self.pieces(label)) {
            (Some(g), Some(l)) => subword_artefact(&g, &l),
            _ => false,
        }
    }

    /// The candidates nearest `texts` by NOTE vector ([`notes`](Self::notes))
    /// that reach the note floor and are not subword artefacts, and what was
    /// held back. For a guess the caller called a description.
    pub fn described(
        &self,
        index: &Index,
        vectors: Option<&IndexVectors>,
        texts: &[String],
        in_scope: &dyn Fn(usize) -> bool,
        limit: usize,
    ) -> Offered {
        let notes = self.notes(index, vectors, texts, in_scope, limit);
        let mut withheld = Withheld::default();
        let kept = sift_notes(
            &notes,
            &self.floor,
            &|c| self.artefact(index, texts, c),
            &mut withheld,
        );
        Offered {
            offers: kept
                .into_iter()
                .map(|candidate| Offer {
                    candidate,
                    evidence: Evidence::NoteVector,
                })
                .collect(),
            withheld,
            floor: self.floor,
        }
    }

    /// The list for a guess that did not resolve: the name ranking (`names`,
    /// best first, as scored by [`score`](Self::score)) and the note ranking,
    /// each cut at the floor ([`Floor`]; a subword artefact is not a match by
    /// meaning), then merged by rank. Which channel leads is the router's
    /// call: a guess of three or more content words with weak spelling
    /// evidence reads as a description, so notes lead two to one; otherwise
    /// names do. Neither is ever shut out. The list may be EMPTY: nothing is
    /// close, and [`Offered::note`] says so. `None` when the channel is absent
    /// (the caller then lists what it always did).
    #[allow(clippy::too_many_arguments)]
    pub fn offers(
        &self,
        index: &Index,
        vectors: Option<&IndexVectors>,
        names: &[Candidate],
        texts: &[String],
        hints: &[String],
        in_scope: &dyn Fn(usize) -> bool,
        limit: usize,
    ) -> Option<Offered> {
        let (true, Some(iv)) = (self.is_active(), vectors) else {
            return None;
        };
        // The note channel reads the guess whole, hint included, as the spike did.
        let wholes: Vec<String> = texts
            .iter()
            .map(|t| match hints.first() {
                Some(h) => format!("{t} {h}"),
                None => t.replace('>', " "),
            })
            .collect();
        let notes = if iv.has_notes() || iv.has_labels() {
            self.notes(index, Some(iv), &wholes, in_scope, limit)
        } else {
            Vec::new()
        };
        let top_lexical = names.first().map_or(0.0, |c| c.lexical);
        let description = wholes
            .iter()
            .any(|t| is_description_like(t, top_lexical, ROUTER_TAU));
        let mut withheld = Withheld::default();
        let artefact = |c: &Candidate| self.artefact(index, texts, c);
        let names = sift(
            names,
            &self.floor,
            self.params.alpha,
            &artefact,
            &mut withheld,
        );
        let notes = sift_notes(&notes, &self.floor, &artefact, &mut withheld);
        Some(Offered {
            offers: shortlist(
                &names,
                &notes,
                Shortlist::Routed { description },
                self.params.alpha,
                limit,
            ),
            withheld,
            floor: self.floor,
        })
    }

    /// The `match` wording of a name-channel candidate.
    pub fn evidence(&self, c: &Candidate) -> Evidence {
        Evidence::of_name(c, self.params.alpha)
    }
}

impl SemanticState {
    /// The candidates in scope NEAREST a free-text description, for `browse`:
    /// names and notes merged by rank, each with the evidence that found it.
    /// With the channel present the names are ranked by the blend and the
    /// notes by vector; without it, by spelling and by BM25 over the notes
    /// (`"lexical"`, `"note-bm25"`), which is all a head without vectors can
    /// say. Nothing here resolves anything. With the channel present the list
    /// is cut at the floor and may be empty: nothing is close.
    pub fn nearest(
        &self,
        index: &Index,
        vectors: Option<&IndexVectors>,
        text: &str,
        lexical: &Params,
        in_scope: &dyn Fn(usize) -> bool,
        limit: usize,
    ) -> Vec<(Candidate, &'static str)> {
        let guess = Guess::new(text);
        let (scores, params) = self.score(index, vectors, &guess, lexical);
        let names = ros_madair_resolve::ranked(index, &scores, in_scope);
        let texts = [text.to_string()];
        if let Some(offered) = self.offers(index, vectors, &names, &texts, &[], in_scope, limit) {
            return offered
                .offers
                .into_iter()
                .map(|o| (o.candidate, o.evidence.as_str()))
                .collect();
        }
        let notes = ros_madair_resolve::describe(index, text, in_scope, limit).unwrap_or_default();
        let top_lexical = names.first().map_or(0.0, |c| c.lexical);
        let description = is_description_like(text, top_lexical, ROUTER_TAU);
        shortlist(
            &names,
            &notes,
            Shortlist::Routed { description },
            params.alpha,
            limit,
        )
        .into_iter()
        .map(|o| {
            (
                o.candidate,
                if o.evidence == Evidence::NoteVector {
                    "note-bm25"
                } else {
                    "lexical"
                },
            )
        })
        .collect()
    }
}

/// What [`SemanticState::offers`] lists for a guess that did not resolve, and
/// what it held back.
pub struct Offered {
    /// Best first; possibly empty.
    pub offers: Vec<Offer>,
    pub withheld: Withheld,
    /// The floor that was applied.
    pub floor: Floor,
}

impl Offered {
    /// Whether any candidate listed was found by meaning.
    pub fn any_by_meaning(&self) -> bool {
        self.offers.iter().any(|o| o.evidence != Evidence::Lexical)
    }

    /// What to tell the caller about the list, after "nothing matches by
    /// spelling": that candidates are listed and how to read them, that only
    /// near spellings are, or that nothing is close.
    pub fn note(&self) -> String {
        let how = "(\"match\" says which found each: its label or its scope note); none was chosen for you";
        if self.floor.is_none() {
            return format!("Listed: the nearest by spelling and by meaning {how}. No similarity floor is calibrated for this model, so the nearest may not be near.");
        }
        let tried = "Do not take a lookalike for it: try other names for the same thing (a generic term for a trade name; several at once as a list)";
        if self.offers.is_empty() {
            format!(
                "Meaning-search found NOTHING CLOSE either (nearest label similarity {:.2}, nearest note {:.2}; this model's floors are {:.2} and {:.2}), so nothing is listed. {tried}.",
                self.withheld.nearest_label, self.withheld.nearest_note, self.floor.label, self.floor.note
            )
        } else if !self.any_by_meaning() {
            format!(
                "Meaning-search found nothing close; listed are near SPELLINGS only, which may be unrelated words {how}. {tried}."
            )
        } else {
            format!("Listed: what is near by spelling or by meaning {how}. Candidates under the similarity floor are left out, so the list may be short.")
        }
    }
}

/// A slot's outcome, and whether it is a question only because spelling and
/// meaning point at different candidates.
pub struct Decision {
    pub outcome: ros_madair_resolve::Outcome,
    pub disagreement: bool,
}

impl SemanticState {
    /// Decide a slot. `blended` is the ranking [`score`](Self::score) gave
    /// (with `params`); `spelt` is the same guess ranked on spelling alone
    /// with the session's own parameters, given exactly when the blend was
    /// used. With it, the slot resolves only where spelling alone agrees
    /// (`ros_madair_resolve::decide_blended`): the channel can turn a
    /// resolution into a question, never the reverse.
    pub fn decide(
        &self,
        blended: &[Candidate],
        params: &Params,
        spelt: Option<&[Candidate]>,
        lexical: &Params,
        guess: &Guess,
        limit: usize,
    ) -> Decision {
        let plain = ros_madair_resolve::decide_ranked(blended, params, limit);
        let Some(spelt) = spelt else {
            return Decision {
                outcome: plain,
                disagreement: false,
            };
        };
        let _ = guess;
        let outcome = ros_madair_resolve::decide_blended(spelt, blended, lexical, params, limit);
        let disagreement = plain.status == ros_madair_resolve::Status::Resolved
            && outcome.status == ros_madair_resolve::Status::Ambiguous;
        Decision {
            outcome,
            disagreement,
        }
    }
}

impl SemanticState {
    /// Resolve ONE guess the way a slot is resolved: scored with the blend
    /// when the channel is present and `vectors` are given, the same evidence
    /// added to both rankings (`adjust`), and decided under the rule that
    /// vectors never grant a resolution. What `explain::alternatives` asks of
    /// each other name of a list, so that "this name alone would have meant X"
    /// is the answer the server would really have given.
    #[allow(clippy::too_many_arguments)]
    pub fn resolve_alone(
        &self,
        index: &Index,
        vectors: Option<&IndexVectors>,
        guess: &Guess,
        lexical: &Params,
        in_scope: &dyn Fn(usize) -> bool,
        adjust: &dyn Fn(&mut Scores),
        limit: usize,
    ) -> ros_madair_resolve::Outcome {
        let (mut scores, params) = self.score(index, vectors, guess, lexical);
        adjust(&mut scores);
        let all = ros_madair_resolve::ranked(index, &scores, in_scope);
        let spelt = (self.is_active() && vectors.is_some()).then(|| {
            let mut s = score(index, guess, lexical);
            adjust(&mut s);
            ros_madair_resolve::ranked(index, &s, in_scope)
        });
        self.decide(&all, &params, spelt.as_deref(), lexical, guess, limit)
            .outcome
    }
}

/// The note on a slot that is a question because spelling and meaning disagree.
pub const DISAGREEMENT_NOTE: &str = "spelling and meaning do not single out one candidate (the first is nearest overall; \"match\" says what found each), so none was chosen for you. Choose by path and pass the id.";
