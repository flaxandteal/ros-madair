// SPDX-License-Identifier: AGPL-3.0-or-later
//! The **vector channel**: pure arithmetic over vectors somebody else made.
//!
//! This crate holds no model and reads no file. A caller hands it
//!
//! - [`IndexVectors`]: for the strings of one [`Index`], the stored vector of
//!   each label string and of each item's note (int8, as a head's
//!   `terms_vectors.parquet` keeps them), looked up by the caller;
//! - [`QueryVectors`]: the guess's texts embedded by the caller's model, which
//!   must be the model the stored vectors came from. [`query_texts`] says
//!   which texts a guess needs.
//!
//! and gets back the same [`Scores`](crate::Scores) the lexical matcher gives,
//! with the leaf blended ([`crate::score_with`]), plus a second, SEPARATE
//! ranking against notes ([`describe_by_vector`]). The two channels are never
//! summed: [`shortlist`] merges them by rank and labels every candidate with
//! the evidence that found it.
//!
//! Hierarchy is not in any vector. Ancestors are matched at query time, as in
//! the lexical matcher; the spike measured blended path vectors at 3–65% on
//! homonyms against 91% for this composition.

use std::collections::{HashMap, HashSet};

use crate::index::Index;
use crate::matcher::{reading_texts, Candidate, Guess};
use crate::text::{content, toks};

const NONE: u32 = u32::MAX;

/// One channel's rows: `dim` int8 values each, with `1 / |row|` beside them.
#[derive(Default)]
struct Rows {
    data: Vec<i8>,
    inv_norm: Vec<f32>,
}

impl Rows {
    fn push(&mut self, v: &[i8]) -> u32 {
        let at = self.inv_norm.len() as u32;
        let norm = v
            .iter()
            .map(|x| (*x as f32) * (*x as f32))
            .sum::<f32>()
            .sqrt();
        self.inv_norm
            .push(if norm > 0.0 { 1.0 / norm } else { 0.0 });
        self.data.extend_from_slice(v);
        at
    }

    /// Cosine of row `at` with `q` (`q_inv_norm` = `1 / |q|`), clamped to `[0, 1]`.
    fn cosine(&self, at: u32, dim: usize, q: &[f32], q_inv_norm: f32) -> f32 {
        let row = &self.data[at as usize * dim..(at as usize + 1) * dim];
        let dot: f32 = row.iter().zip(q).map(|(a, b)| *a as f32 * *b).sum();
        (dot * self.inv_norm[at as usize] * q_inv_norm).clamp(0.0, 1.0)
    }
}

/// The stored vectors for one [`Index`]: per distinct label string, and per
/// item's note. A string the caller has no vector for is simply absent; it is
/// then matched lexically.
pub struct IndexVectors {
    dim: usize,
    /// Per index string: its row in `labels`, or [`NONE`].
    label_at: Vec<u32>,
    labels: Rows,
    /// Per item: its note's row in `notes`, or [`NONE`].
    note_at: Vec<u32>,
    notes: Rows,
    /// Per item: the index string of its display label (the note channel's
    /// stand-in for an item with no note of its own).
    display: Vec<u32>,
}

impl IndexVectors {
    /// Look every label string and every note of `index` up through the two
    /// closures (`None` = no vector). A vector of the wrong length is ignored.
    pub fn build<'v>(
        index: &Index,
        dim: usize,
        label: &dyn Fn(&str) -> Option<&'v [i8]>,
        note: &dyn Fn(&str) -> Option<&'v [i8]>,
    ) -> Self {
        let mut out = IndexVectors {
            dim,
            label_at: Vec::with_capacity(index.strings().len()),
            labels: Rows::default(),
            note_at: Vec::with_capacity(index.len()),
            notes: Rows::default(),
            display: Vec::with_capacity(index.len()),
        };
        for s in index.strings() {
            out.label_at.push(match label(s) {
                Some(v) if v.len() == dim => out.labels.push(v),
                _ => NONE,
            });
        }
        let by_string: HashMap<&str, u32> = index
            .strings()
            .iter()
            .enumerate()
            .map(|(j, s)| (s.as_str(), j as u32))
            .collect();
        let mut seen: HashMap<&str, u32> = HashMap::new();
        for i in 0..index.len() {
            let at = match index.item(i).note.as_deref() {
                Some(text) => match seen.get(text) {
                    Some(at) => *at,
                    None => {
                        let at = match note(text) {
                            Some(v) if v.len() == dim => out.notes.push(v),
                            _ => NONE,
                        };
                        seen.insert(text, at);
                        at
                    }
                },
                None => NONE,
            };
            out.note_at.push(at);
            out.display
                .push(by_string.get(index.label(i)).copied().unwrap_or(NONE));
        }
        out
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    /// `(label strings with a vector, label strings)`.
    pub fn label_coverage(&self) -> (usize, usize) {
        (self.labels.inv_norm.len(), self.label_at.len())
    }

    /// `(distinct notes with a vector, items with a note vector)`.
    pub fn note_coverage(&self) -> (usize, usize) {
        (
            self.notes.inv_norm.len(),
            self.note_at.iter().filter(|a| **a != NONE).count(),
        )
    }

    /// Whether any label string has a vector.
    pub fn has_labels(&self) -> bool {
        !self.labels.inv_norm.is_empty()
    }

    /// Whether any note has a vector.
    pub fn has_notes(&self) -> bool {
        !self.notes.inv_norm.is_empty()
    }

    fn inv_norm(q: &[f32]) -> f32 {
        let n = q.iter().map(|x| x * x).sum::<f32>().sqrt();
        if n > 0.0 {
            1.0 / n
        } else {
            0.0
        }
    }

    /// Per index string: cosine with `q` in `[0, 1]`, NaN where the string has
    /// no vector. A query of the wrong length matches nothing (all NaN).
    pub fn label_sims(&self, q: &[f32]) -> Vec<f32> {
        if q.len() != self.dim {
            return vec![f32::NAN; self.label_at.len()];
        }
        let qn = Self::inv_norm(q);
        self.label_at
            .iter()
            .map(|at| {
                if *at == NONE {
                    f32::NAN
                } else {
                    self.labels.cosine(*at, self.dim, q, qn)
                }
            })
            .collect()
    }

    /// [`label_sims`](Self::label_sims) for ONE index string.
    pub fn label_sim(&self, string: usize, q: &[f32]) -> f32 {
        match self.label_at.get(string) {
            Some(&at) if at != NONE && q.len() == self.dim => {
                self.labels.cosine(at, self.dim, q, Self::inv_norm(q))
            }
            _ => f32::NAN,
        }
    }

    /// Per item: cosine of `q` with its note's vector; for an item with no
    /// note vector, with its display label's vector (so it is not unreachable
    /// by description); NaN where it has neither. The `bool` says whether the
    /// figure came from a note.
    pub fn note_sims(&self, q: &[f32]) -> Vec<(f32, bool)> {
        if q.len() != self.dim {
            return vec![(f32::NAN, false); self.note_at.len()];
        }
        let qn = Self::inv_norm(q);
        (0..self.note_at.len())
            .map(|i| {
                if self.note_at[i] != NONE {
                    (self.notes.cosine(self.note_at[i], self.dim, q, qn), true)
                } else {
                    match self.display[i] {
                        NONE => (f32::NAN, false),
                        j => match self.label_at[j as usize] {
                            NONE => (f32::NAN, false),
                            at => (self.labels.cosine(at, self.dim, q, qn), false),
                        },
                    }
                }
            })
            .collect()
    }
}

/// The guess's texts as vectors, from the caller's model. Two maps, because a
/// model may want a different query instruction per channel: `label` vectors
/// are compared with label vectors, `note` vectors with note vectors.
#[derive(Default)]
pub struct QueryVectors {
    label: HashMap<String, Vec<f32>>,
    note: HashMap<String, Vec<f32>>,
}

impl QueryVectors {
    pub fn new() -> Self {
        Self::default()
    }
    /// The vector of `text` for the label channel.
    pub fn insert_label(&mut self, text: impl Into<String>, v: Vec<f32>) {
        self.label.insert(text.into(), v);
    }
    /// The vector of `text` for the note channel (embedded with the model's
    /// query instruction, if it has one).
    pub fn insert_note(&mut self, text: impl Into<String>, v: Vec<f32>) {
        self.note.insert(text.into(), v);
    }
    pub fn label(&self, text: &str) -> Option<&[f32]> {
        self.label.get(text).map(Vec::as_slice)
    }
    pub fn note(&self, text: &str) -> Option<&[f32]> {
        self.note.get(text).map(Vec::as_slice)
    }
    pub fn len(&self) -> usize {
        self.label.len() + self.note.len()
    }
    pub fn is_empty(&self) -> bool {
        self.label.is_empty() && self.note.is_empty()
    }
}

/// A vector channel for one scoring call.
pub struct Semantic<'a> {
    pub vectors: &'a IndexVectors,
    pub queries: &'a QueryVectors,
}

/// Every text [`crate::score_with`] will compare with LABEL vectors for this
/// guess, distinct, in first-use order: each name, each hint segment and, for
/// a flat guess, each name/hint split it reads. Embed these (no instruction)
/// and put them in [`QueryVectors::insert_label`]. Empty texts are left out.
pub fn query_texts(index: &Index, guess: &Guess) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<String> = Vec::new();
    let hints: Vec<Option<&str>> = if guess.under.is_empty() {
        vec![None]
    } else {
        guess.under.iter().map(|u| Some(u.as_str())).collect()
    };
    for text in &guess.texts {
        for hint in &hints {
            reading_texts(index, text, *hint, &mut |t: &str| {
                if !t.trim().is_empty() && seen.insert(t.to_string()) {
                    out.push(t.to_string());
                }
            });
        }
    }
    out
}

/// The spike's router: a guess reads as a DESCRIPTION, not a name, when it has
/// three or more content words and the best name candidate has little lexical
/// grounding (below `tau`). On the spike's queries this sent 97% of blind
/// paraphrases and no name or misspelling to the note channel, and also 19%
/// of flat homonym phrases ("ash left after burning"): a caller that knows
/// which it means should say so instead.
pub fn is_description_like(text: &str, top_lexical: f32, tau: f32) -> bool {
    content(&toks(text)).len() >= 3 && top_lexical < tau
}

/// The description channel over NOTE vectors: the candidates in scope ranked
/// by cosine of `q` (the guess embedded for the note channel) with their
/// note's vector. Like [`crate::describe`], never a resolution: a list.
/// `Candidate::score` and `semantic` are the cosine; `via` is `None`.
pub fn describe_by_vector(
    index: &Index,
    vectors: &IndexVectors,
    q: &[f32],
    in_scope: &dyn Fn(usize) -> bool,
    limit: usize,
) -> Vec<Candidate> {
    let sims = vectors.note_sims(q);
    let mut out: Vec<Candidate> = (0..index.len())
        .filter(|&i| {
            !sims[i].0.is_nan() && sims[i].0 > 0.0 && index.item(i).selectable && in_scope(i)
        })
        .map(|i| Candidate {
            item: i,
            score: sims[i].0,
            leaf: 0.0,
            context: 0.0,
            via: None,
            alternative: 0,
            lexical: 0.0,
            semantic: sims[i].0,
        })
        .collect();
    out.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.item.cmp(&b.item))
    });
    out.truncate(limit);
    out
}

/// Decide a slot scored WITH vectors, under the rule that vectors may withhold
/// a resolution but never grant one.
///
/// `blended` is the ranking by blended score (decided with `params`),
/// `lexical` the ranking the same guess gets on spelling alone (decided with
/// `lexical_params`: what a server without vectors would do). The slot
/// resolves to X only when BOTH do: the blended ranking puts X alone at the
/// top with enough lexical evidence, and spelling alone resolves to X too.
/// Otherwise the caller is asked ([`Status::Ambiguous`]):
///
/// - spelling alone TIES X with others (homonyms; two of the caller's
///   alternative names each matching a different item): the tie stands, listed
///   in blended order. Two texts always have SOME cosine, so letting vectors
///   split a lexical tie would split every one of them, on a hint or on none;
/// - spelling alone resolves to something else, or to nothing: the blended
///   choice first, then what spelling would have taken.
///
/// So the set of guesses that resolve with vectors is a subset of those that
/// resolve without, each to the same item: turning vectors on can turn a
/// resolution into a question and never the reverse.
pub fn decide_blended(
    lexical: &[Candidate],
    blended: &[Candidate],
    lexical_params: &crate::Params,
    params: &crate::Params,
    limit: usize,
) -> crate::Outcome {
    use crate::{decide_ranked, Outcome, Status};
    let out = decide_ranked(blended, params, limit);
    if out.status != Status::Resolved {
        return out;
    }
    let x = out.candidates[0].item;
    let spelt = decide_ranked(lexical, lexical_params, limit);
    if spelt.status == Status::Resolved && spelt.candidates[0].item == x {
        return out;
    }
    // What spelling alone would have taken (its tie set; or its nearest three,
    // if it would have taken nothing), as the BLENDED ranking scores and
    // orders them, after the blended choice.
    let theirs: Vec<usize> = match spelt.status {
        Status::Unmatched => spelt.candidates.iter().take(3).map(|c| c.item).collect(),
        _ => spelt.candidates.iter().map(|c| c.item).collect(),
    };
    let mut candidates = vec![out.candidates[0]];
    for c in blended {
        if c.item != x && theirs.contains(&c.item) {
            candidates.push(*c);
        }
    }
    candidates.truncate(limit.max(2));
    if candidates.len() < 2 {
        // Spelling's choice is out of scope here; offer the runner-up instead.
        candidates.extend(blended.iter().filter(|c| c.item != x).take(1).copied());
    }
    Outcome {
        status: Status::Ambiguous,
        candidates,
    }
}

/// Which evidence put a candidate in a shortlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    /// The spelling of a label: the larger part of its leaf is lexical.
    Lexical,
    /// The meaning of a label: the larger part of its leaf is vector similarity.
    LabelVector,
    /// Its scope note (or description) is near the guess.
    NoteVector,
}

impl Evidence {
    /// The wording used in responses.
    pub fn as_str(&self) -> &'static str {
        match self {
            Evidence::Lexical => "lexical",
            Evidence::LabelVector => "label-vector",
            Evidence::NoteVector => "note-vector",
        }
    }

    /// The evidence behind a NAME-channel candidate scored with `alpha`.
    pub fn of_name(c: &Candidate, alpha: f32) -> Evidence {
        if alpha * c.lexical >= (1.0 - alpha) * c.semantic {
            Evidence::Lexical
        } else {
            Evidence::LabelVector
        }
    }
}

/// One shortlisted candidate and why it is there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Offer {
    pub candidate: Candidate,
    pub evidence: Evidence,
}

/// How the name ranking and the note ranking become one list. Never by adding
/// their scores: they are different quantities.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shortlist {
    /// The name ranking only.
    Name,
    /// The note ranking only.
    Note,
    /// Alternate, name first; a candidate both found is listed once, at its
    /// earlier place, with the evidence of the channel that put it there.
    Interleave,
    /// The note ranking first when `true`, else the name ranking first; in
    /// both cases the other channel fills every third place, so neither is
    /// ever shut out.
    Routed { description: bool },
}

/// Merge `name` (best first, from [`crate::ranked`]) and `note` (best first,
/// from [`describe_by_vector`]) into at most `limit` offers. `alpha` is the
/// [`Params::alpha`](crate::Params::alpha) the names were scored with.
pub fn shortlist(
    name: &[Candidate],
    note: &[Candidate],
    how: Shortlist,
    alpha: f32,
    limit: usize,
) -> Vec<Offer> {
    let name_offer = |c: &Candidate| Offer {
        candidate: *c,
        evidence: Evidence::of_name(c, alpha),
    };
    let note_offer = |c: &Candidate| Offer {
        candidate: *c,
        evidence: Evidence::NoteVector,
    };
    // `pattern[k]`: whether place k is taken from the name ranking.
    let pattern: &[bool] = match how {
        Shortlist::Name => &[true],
        Shortlist::Note => &[false],
        Shortlist::Interleave => &[true, false],
        Shortlist::Routed { description: true } => &[false, false, true],
        Shortlist::Routed { description: false } => &[true, true, false],
    };
    let only_one = pattern.len() == 1;
    let mut out: Vec<Offer> = Vec::with_capacity(limit);
    let mut seen: HashSet<usize> = HashSet::new();
    let (mut a, mut b) = (name.iter(), note.iter());
    let mut k = 0usize;
    let (mut a_done, mut b_done) = (false, false);
    while out.len() < limit && !(a_done && b_done) {
        let from_name = pattern[k % pattern.len()];
        k += 1;
        if from_name {
            match a.find(|c| !seen.contains(&c.item)) {
                Some(c) => {
                    seen.insert(c.item);
                    out.push(name_offer(c));
                }
                None => a_done = true,
            }
            if only_one {
                b_done = true;
            }
        } else {
            match b.find(|c| !seen.contains(&c.item)) {
                Some(c) => {
                    seen.insert(c.item);
                    out.push(note_offer(c));
                }
                None => b_done = true,
            }
            if only_one {
                a_done = true;
            }
        }
    }
    out
}

// ---------------------------------------------------------------- the floor

/// The least evidence a candidate needs to be OFFERED for a guess that did not
/// resolve. Any two texts have some cosine, so a list of "the nearest twenty"
/// is always full, of whatever happens to be nearest: for a word the model
/// does not know (`perspex`) that is its spelling lookalikes (perspiration,
/// peroba, persimmon). Below the floor a candidate is withheld, and a guess
/// with nothing above it is answered "nothing close".
///
/// The two cosine floors belong to a MODEL: its similarities have their own
/// scale (unrelated short strings sit near 0.5 under `bge-small-en-v1.5`, near
/// 0.75 under `e5-base-v2`). [`Floor::for_model`] has the calibrated ones;
/// `docs/design/term-vectors.md`, "Saying nothing close", has the curve each
/// was read from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Floor {
    /// Least cosine with a LABEL for a candidate found by meaning.
    pub label: f32,
    /// Least cosine with a NOTE (scope note, description).
    pub note: f32,
    /// Least lexical evidence for a candidate found by spelling. Not a
    /// property of the model.
    pub lexical: f32,
}

/// The lexical floor that goes with any calibrated model: just under
/// [`Params::accept`](crate::Params::accept) (0.6), so a near miss in
/// spelling is offered and a shared trigram is not.
pub const LEXICAL_FLOOR: f32 = 0.55;

impl Floor {
    /// No floor: every candidate is offered, as before there was one.
    pub const NONE: Floor = Floor {
        label: 0.0,
        note: 0.0,
        lexical: 0.0,
    };

    pub fn new(label: f32, note: f32) -> Self {
        Floor {
            label,
            note,
            lexical: LEXICAL_FLOOR,
        }
    }

    /// The floor measured for a model, by the id its vector files carry.
    /// `None` for a model nobody calibrated: its candidates cannot be floored
    /// (a floor borrowed from another model's scale would withhold everything
    /// or nothing), and a caller should say so.
    pub fn for_model(model: &str) -> Option<Floor> {
        match model {
            "BAAI/bge-small-en-v1.5" => Some(Floor::new(0.74, 0.64)),
            _ => None,
        }
    }

    pub fn is_none(&self) -> bool {
        *self == Floor::NONE
    }
}

/// The share of a guess's letters that a label accounts for by SHARED WORD
/// PIECES alone, at which the label's vector similarity is called a subword
/// artefact ([`subword_artefact`]).
pub const ARTEFACT_SHARE: f32 = 0.3;

/// How much of a guess a label accounts for through the word pieces of words
/// the tokenizer had to cut up: the letters of those shared pieces over the
/// letters of the guess's content words, in `[0, 1]`. `guess` and `label` are
/// the tokenizer's pieces per word (`Embedder::pieces`): `perspex` is
/// `[["per", "sp", "ex"]]`, `perspiration` `[["per", "sp", "ira", "tion"]]`,
/// and the share is 5 of 7.
///
/// Not counted: a guess word the model has whole (one piece); a stop word; a
/// piece of one letter; and a cut guess word that the label CONTAINS WHOLE
/// (`polyester` in `polyester resin` is the word itself, not a lookalike).
pub fn piece_share(guess: &[Vec<String>], label: &[Vec<String>]) -> f32 {
    let lower = |w: &Vec<String>| -> String { w.concat().to_lowercase() };
    let label_words: HashSet<String> = label.iter().map(lower).collect();
    let label_pieces: HashSet<String> = label
        .iter()
        .flatten()
        .map(|p| p.to_lowercase())
        .filter(|p| p.chars().count() >= 2)
        .collect();
    let (mut shared, mut total) = (0usize, 0usize);
    for w in guess {
        let word = lower(w);
        if crate::text::is_stop(crate::text::stem(&word))
            || !word.chars().any(char::is_alphanumeric)
        {
            continue;
        }
        total += word.chars().count();
        if w.len() < 2 || label_words.contains(&word) {
            continue;
        }
        shared += w
            .iter()
            .filter(|p| label_pieces.contains(&p.to_lowercase()))
            .map(|p| p.chars().count())
            .sum::<usize>();
    }
    if total == 0 {
        0.0
    } else {
        shared as f32 / total as f32
    }
}

/// Whether a label's vector similarity to a guess is a SUBWORD ARTEFACT: the
/// label accounts for [`ARTEFACT_SHARE`] or more of the guess by shared word
/// pieces ([`piece_share`]).
///
/// A word in one piece has an entry of its own in the model. A word in
/// several has none: its vector is composed from its pieces, and its nearest
/// neighbours are then the strings that share them, which is spelling by
/// another route and no evidence of meaning. Such a candidate has its vector
/// similarity discounted to nothing; it may still be offered on its spelling.
pub fn subword_artefact(guess: &[Vec<String>], label: &[Vec<String>]) -> bool {
    piece_share(guess, label) >= ARTEFACT_SHARE
}

/// What [`sift`] and [`sift_notes`] held back, for the answer to say.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Withheld {
    /// Name candidates under both the label floor and the lexical floor.
    pub names: usize,
    /// Of the name candidates offered or withheld, those whose vector
    /// similarity was discounted as a subword artefact.
    pub artefacts: usize,
    /// Note candidates under the note floor.
    pub notes: usize,
    /// The best label cosine seen among the candidates that had no better
    /// claim (0 when there was none): what "nothing close" was measured as.
    pub nearest_label: f32,
    /// The best note cosine seen.
    pub nearest_note: f32,
}

/// Apply the floor to a NAME ranking (best first, from [`crate::ranked`] on
/// blended scores). A candidate is kept when its vector similarity reaches
/// `floor.label` and is not a subword artefact (`artefact(candidate)`), or its
/// lexical evidence reaches `floor.lexical`. One kept on spelling alone has
/// its vector part taken out of its score (`alpha` is the
/// [`Params::alpha`](crate::Params::alpha) it was scored with) and of
/// `semantic`, so it is ordered and labelled as what it is. The result is best
/// first again.
pub fn sift(
    names: &[Candidate],
    floor: &Floor,
    alpha: f32,
    artefact: &dyn Fn(&Candidate) -> bool,
    withheld: &mut Withheld,
) -> Vec<Candidate> {
    if floor.is_none() {
        return names.to_vec();
    }
    let mut out: Vec<Candidate> = Vec::new();
    for c in names {
        let near = c.semantic >= floor.label && c.semantic > c.lexical;
        let spelt = c.lexical >= floor.lexical;
        // Only ask about pieces where the answer changes something.
        let vector = near && {
            let art = artefact(c);
            withheld.artefacts += art as usize;
            !art
        };
        if vector {
            out.push(*c);
        } else if spelt {
            let part = (1.0 - alpha) * c.semantic;
            out.push(Candidate {
                score: c.score - part,
                leaf: c.leaf - part,
                semantic: 0.0,
                ..*c
            });
        } else {
            withheld.names += 1;
            if !near && c.semantic > withheld.nearest_label {
                withheld.nearest_label = c.semantic;
            }
        }
    }
    out.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.item.cmp(&b.item))
    });
    out
}

/// Apply the floor to a NOTE ranking (from [`describe_by_vector`]): a
/// candidate is kept when its cosine reaches `floor.note` and it is not a
/// subword artefact (`artefact(candidate)`, asked of the item's own label: a
/// note that defines `perfluoropolyether` is near `perspex` for the same
/// reason the label is).
pub fn sift_notes(
    notes: &[Candidate],
    floor: &Floor,
    artefact: &dyn Fn(&Candidate) -> bool,
    withheld: &mut Withheld,
) -> Vec<Candidate> {
    if floor.is_none() {
        return notes.to_vec();
    }
    let mut out = Vec::with_capacity(notes.len());
    for c in notes {
        if c.score >= floor.note {
            if artefact(c) {
                withheld.artefacts += 1;
                withheld.notes += 1;
            } else {
                out.push(*c);
            }
        } else {
            withheld.notes += 1;
            if c.score > withheld.nearest_note {
                withheld.nearest_note = c.score;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        decide_ranked, ranked, score, score_with, IndexOptions, Item, LabelKind, Params, Status,
    };

    #[test]
    fn a_cut_word_is_accounted_for_by_its_lookalikes_and_a_known_word_by_nothing() {
        let p = |words: &[&[&str]]| -> Vec<Vec<String>> {
            words
                .iter()
                .map(|w| w.iter().map(|x| x.to_string()).collect())
                .collect()
        };
        // bge-small's WordPiece, as measured.
        let perspex = p(&[&["per", "sp", "ex"]]);
        let perspiration = p(&[&["per", "sp", "ira", "tion"]]);
        assert!((piece_share(&perspex, &perspiration) - 5.0 / 7.0).abs() < 1e-6);
        assert!(subword_artefact(&perspex, &perspiration));
        assert!(subword_artefact(&perspex, &p(&[&["Per", "lite"]])));
        assert!(!subword_artefact(&perspex, &p(&[&["pepper"]])));
        assert!(!subword_artefact(
            &perspex,
            &p(&[&["poly", "met", "hyl"], &["met", "ha", "cr", "yla", "te"]])
        ));
        // A word the model has whole is never an artefact, whatever it shares.
        assert_eq!(
            piece_share(&p(&[&["petrol"]]), &p(&[&["petrol", "eum"]])),
            0.0
        );
        // One letter is not a piece worth the name; nor is a stop word's.
        assert_eq!(piece_share(&p(&[&["PV", "C"]]), &p(&[&["c", "oal"]])), 0.0);
        assert_eq!(
            piece_share(
                &p(&[&["the", "se"], &["gold"]]),
                &p(&[&["the", "rm", "al"]])
            ),
            0.0
        );
        // A cut word the label contains whole is the word, not a lookalike.
        let guess = p(&[&["poly", "ester"], &["plastic"], &["resin"]]);
        assert_eq!(piece_share(&guess, &p(&[&["poly", "ester"]])), 0.0);
        assert!(subword_artefact(&guess, &p(&[&["poly", "ester", "s"]])));
        // One cut word in a long guess does not explain the whole guess.
        let guess = p(&[&["black"], &["glass", "y"], &["volcanic"], &["stone"]]);
        assert!(piece_share(&guess, &p(&[&["volcanic"], &["glass"]])) < ARTEFACT_SHARE);
        assert_eq!(piece_share(&[], &perspiration), 0.0);
    }

    #[test]
    fn the_floor_withholds_weak_candidates_and_discounts_artefacts() {
        let floor = Floor::new(0.74, 0.64);
        let c = |item: usize, lexical: f32, semantic: f32| Candidate {
            item,
            score: 0.5 * lexical + 0.5 * semantic,
            leaf: 0.5 * lexical + 0.5 * semantic,
            context: 0.0,
            via: None,
            alternative: 0,
            lexical,
            semantic,
        };
        // perspex, as bge-small scores it: perspiration, perlite, pepper,
        // and a real neighbour by meaning that shares nothing.
        let names = [
            c(1, 0.38, 0.78), // lookalike over the floor: an artefact
            c(2, 0.00, 0.80), // by meaning
            c(3, 0.26, 0.72), // under the floor
            c(4, 0.58, 0.54), // a near spelling
            c(5, 0.51, 0.54), // neither
        ];
        let mut w = Withheld::default();
        let kept = sift(&names, &floor, 0.5, &|c| c.item == 1, &mut w);
        let got: Vec<(usize, Evidence)> = kept
            .iter()
            .map(|c| (c.item, Evidence::of_name(c, 0.5)))
            .collect();
        assert_eq!(
            got,
            vec![(2, Evidence::LabelVector), (4, Evidence::Lexical)]
        );
        // The near spelling is scored on its spelling alone.
        assert!((kept[1].score - 0.29).abs() < 1e-6 && kept[1].semantic == 0.0);
        assert_eq!((w.names, w.artefacts), (3, 1));
        assert!((w.nearest_label - 0.72).abs() < 1e-6);
        // With every candidate an artefact or weak: nothing.
        let mut w = Withheld::default();
        assert!(sift(&names[..1], &floor, 0.5, &|_| true, &mut w).is_empty());
        // No floor: untouched, and nobody is asked about pieces.
        let mut w = Withheld::default();
        let all = sift(&names, &Floor::NONE, 0.5, &|_| panic!("not asked"), &mut w);
        assert_eq!(all.len(), 5);
        assert_eq!(w, Withheld::default());
        // Notes: the floor, nothing else.
        let notes = [c(7, 0.0, 0.0), c(8, 0.0, 0.0)];
        let notes = [
            Candidate {
                score: 0.70,
                ..notes[0]
            },
            Candidate {
                score: 0.61,
                ..notes[1]
            },
        ];
        let mut w = Withheld::default();
        let kept = sift_notes(&notes, &floor, &|_| false, &mut w);
        assert_eq!(kept.len(), 1);
        assert_eq!(w.notes, 1);
        assert!((w.nearest_note - 0.61).abs() < 1e-6);
        // A note over the floor whose term is a lookalike is withheld too.
        let mut w = Withheld::default();
        assert!(sift_notes(&notes, &floor, &|c| c.item == 7, &mut w).is_empty());
        assert_eq!((w.notes, w.artefacts), (2, 1));
        assert_eq!(
            sift_notes(&notes, &Floor::NONE, &|_| panic!("not asked"), &mut w).len(),
            2
        );
        assert!(Floor::for_model("BAAI/bge-small-en-v1.5").is_some());
        assert!(Floor::for_model("somebody/else").is_none());
    }

    /// Toy 4-d space, axes: metal, colour, stone, glassy.
    fn v(x: [f32; 4]) -> Vec<i8> {
        let n = x.iter().map(|a| a * a).sum::<f32>().sqrt();
        x.iter().map(|a| (a / n * 127.0).round() as i8).collect()
    }

    fn table() -> HashMap<&'static str, Vec<i8>> {
        HashMap::from([
            ("Materials", v([0.5, 0.2, 0.5, 0.2])),
            ("metal", v([1.0, 0.0, 0.0, 0.0])),
            ("Colours", v([0.0, 1.0, 0.0, 0.0])),
            ("gold", v([0.7, 0.7, 0.0, 0.0])),
            ("mercury", v([0.9, 0.1, 0.0, 0.2])),
            ("obsidian", v([0.0, 0.2, 0.7, 0.7])),
            ("slate", v([0.0, 0.1, 1.0, 0.0])),
        ])
    }

    fn notes() -> HashMap<&'static str, Vec<i8>> {
        HashMap::from([
            ("A black volcanic glass.", v([0.0, 0.3, 0.5, 0.9])),
            ("A liquid silvery metal.", v([1.0, 0.2, 0.0, 0.1])),
        ])
    }

    fn index() -> Index {
        Index::build(
            vec![
                Item::new("materials")
                    .label(LabelKind::Preferred, "Materials")
                    .context_only(),
                Item::new("colours")
                    .label(LabelKind::Preferred, "Colours")
                    .context_only(),
                Item::new("metal")
                    .label(LabelKind::Preferred, "metal")
                    .parent("materials"),
                Item::new("au")
                    .label(LabelKind::Preferred, "gold")
                    .parent("metal"),
                Item::new("gold-colour")
                    .label(LabelKind::Preferred, "gold")
                    .parent("colours"),
                Item::new("hg")
                    .label(LabelKind::Preferred, "mercury")
                    .parent("metal")
                    .note("A liquid silvery metal."),
                Item::new("obs")
                    .label(LabelKind::Preferred, "obsidian")
                    .parent("materials")
                    .note("A black volcanic glass."),
                Item::new("slate")
                    .label(LabelKind::Preferred, "slate")
                    .parent("materials"),
                // No vector for this one anywhere.
                Item::new("tach")
                    .label(LabelKind::Preferred, "tachylite")
                    .parent("materials"),
            ],
            &IndexOptions::default(),
        )
    }

    #[allow(clippy::type_complexity)]
    fn vectors(
        ix: &Index,
    ) -> (
        HashMap<&'static str, Vec<i8>>,
        HashMap<&'static str, Vec<i8>>,
    ) {
        let _ = ix;
        (table(), notes())
    }

    fn build<'a>(
        ix: &Index,
        t: &'a HashMap<&'static str, Vec<i8>>,
        n: &'a HashMap<&'static str, Vec<i8>>,
    ) -> IndexVectors {
        IndexVectors::build(ix, 4, &|s| t.get(s).map(Vec::as_slice), &|s| {
            n.get(s).map(Vec::as_slice)
        })
    }

    fn at(ix: &Index, id: &str) -> usize {
        ix.position(id).unwrap()
    }

    #[test]
    fn cosine_over_int8_matches_float_and_missing_strings_are_nan() {
        let ix = index();
        let (t, n) = vectors(&ix);
        let iv = build(&ix, &t, &n);
        assert_eq!(iv.label_coverage(), (7, 8));
        assert_eq!(iv.note_coverage(), (2, 2));
        let sims = iv.label_sims(&[1.0, 0.0, 0.0, 0.0]);
        let j = |s: &str| ix.strings().iter().position(|x| x == s).unwrap();
        assert!((sims[j("metal")] - 1.0).abs() < 1e-3);
        assert!((sims[j("gold")] - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.01);
        assert_eq!(sims[j("Colours")], 0.0);
        assert!(sims[j("tachylite")].is_nan());
        // The query's length does not matter, only its direction.
        let scaled = iv.label_sims(&[5.0, 0.0, 0.0, 0.0]);
        assert!((scaled[j("gold")] - sims[j("gold")]).abs() < 1e-6);
        // A query from another space (wrong length) matches nothing.
        assert!(iv.label_sims(&[1.0, 0.0]).iter().all(|x| x.is_nan()));
    }

    #[test]
    fn without_a_query_vector_scoring_is_exactly_lexical() {
        let ix = index();
        let (t, n) = vectors(&ix);
        let iv = build(&ix, &t, &n);
        let q = QueryVectors::new();
        let sem = Semantic {
            vectors: &iv,
            queries: &q,
        };
        let p = Params::hybrid();
        let g = Guess::new("gold").under("metal");
        let a = score(&ix, &g, &p);
        let b = score_with(&ix, &g, &p, Some(&sem));
        assert_eq!(a.score, b.score);
        assert_eq!(a.leaf, b.leaf);
        assert_eq!(b.leaf, b.lexical);
        assert!(b.semantic.iter().all(|x| *x == 0.0));
    }

    #[test]
    fn the_leaf_is_the_alpha_blend_and_lexical_is_reported_beside_it() {
        let ix = index();
        let (t, n) = vectors(&ix);
        let iv = build(&ix, &t, &n);
        let mut q = QueryVectors::new();
        // "quicksilver" shares no letters worth the name with "mercury"; its
        // vector is mercury's.
        q.insert_label("quicksilver", vec![0.9, 0.1, 0.0, 0.2]);
        let sem = Semantic {
            vectors: &iv,
            queries: &q,
        };
        let p = Params::hybrid();
        let s = score_with(&ix, &Guess::new("quicksilver"), &p, Some(&sem));
        let hg = at(&ix, "hg");
        assert!(s.lexical[hg] < 0.3);
        assert!((s.semantic[hg] - 1.0).abs() < 0.01);
        assert!((s.leaf[hg] - (0.5 * s.lexical[hg] + 0.5 * s.semantic[hg])).abs() < 1e-5);
        // An item with no vector keeps its lexical score, unhalved.
        let tach = at(&ix, "tach");
        assert_eq!(s.leaf[tach], s.lexical[tach]);
        assert_eq!(s.semantic[tach], 0.0);
        // Mercury is first by a distance …
        let all = ranked(&ix, &s, &|_| true);
        assert_eq!(all[0].item, hg);
        // … and still NOT resolved: vectors order candidates, they do not accept.
        assert_eq!(decide_ranked(&all, &p, 5).status, Status::Unmatched);
        // Unless the caller explicitly lets vectors accept.
        let loose = Params {
            accept_vector: Some(0.45),
            ..p
        };
        assert_eq!(decide_ranked(&all, &loose, 5).status, Status::Resolved);
    }

    #[test]
    fn an_exact_label_beats_a_nearer_vector() {
        let ix = index();
        let (t, n) = vectors(&ix);
        let iv = build(&ix, &t, &n);
        let mut q = QueryVectors::new();
        // The model thinks "slate" means obsidian. The spelling says slate.
        q.insert_label("slate", vec![0.0, 0.2, 0.7, 0.7]);
        let sem = Semantic {
            vectors: &iv,
            queries: &q,
        };
        let p = Params::hybrid();
        let s = score_with(&ix, &Guess::new("slate"), &p, Some(&sem));
        let all = ranked(&ix, &s, &|_| true);
        assert_eq!(all[0].item, at(&ix, "slate"));
        let out = decide_ranked(&all, &p, 5);
        assert_eq!(out.status, Status::Resolved);
        assert_eq!(Evidence::of_name(&all[0], p.alpha), Evidence::Lexical);
        assert_eq!(Evidence::of_name(&all[1], p.alpha), Evidence::LabelVector);
    }

    #[test]
    fn identical_labels_still_tie_exactly_and_a_hint_still_splits_them() {
        let ix = index();
        let (t, n) = vectors(&ix);
        let iv = build(&ix, &t, &n);
        let mut q = QueryVectors::new();
        q.insert_label("gold", vec![0.7, 0.7, 0.0, 0.0]);
        q.insert_label("metal", vec![1.0, 0.0, 0.0, 0.0]);
        q.insert_label("colour", vec![0.0, 1.0, 0.0, 0.0]);
        let sem = Semantic {
            vectors: &iv,
            queries: &q,
        };
        let p = Params::hybrid();
        let bare = score_with(&ix, &Guess::new("gold"), &p, Some(&sem));
        let out = decide_ranked(&ranked(&ix, &bare, &|_| true), &p, 5);
        assert_eq!(out.status, Status::Ambiguous);
        assert_eq!(out.candidates.len(), 2);
        let metal = score_with(&ix, &Guess::new("gold").under("metal"), &p, Some(&sem));
        let out = decide_ranked(&ranked(&ix, &metal, &|_| true), &p, 5);
        assert_eq!(out.status, Status::Resolved);
        assert_eq!(out.candidates[0].item, at(&ix, "au"));
        // A hint that matches no ancestor by spelling ("colour" against
        // "Colours" does, so use one that only the vector knows).
        let mut q2 = QueryVectors::new();
        q2.insert_label("gold", vec![0.7, 0.7, 0.0, 0.0]);
        q2.insert_label("hue", vec![0.0, 1.0, 0.0, 0.0]);
        let sem2 = Semantic {
            vectors: &iv,
            queries: &q2,
        };
        let hue = score_with(&ix, &Guess::new("gold").under("hue"), &p, Some(&sem2));
        let out = decide_ranked(&ranked(&ix, &hue, &|_| true), &p, 5);
        assert_eq!(out.status, Status::Resolved);
        assert_eq!(out.candidates[0].item, at(&ix, "gold-colour"));
    }

    #[test]
    fn vectors_may_withhold_a_resolution_but_never_grant_one() {
        let ix = index();
        let p = Params::hybrid();
        let lex_p = Params::default();
        let c = |item: usize, score: f32, lexical: f32| Candidate {
            item,
            score,
            leaf: lexical,
            context: 0.0,
            via: None,
            alternative: 0,
            lexical,
            semantic: 0.5,
        };
        let (a, b, d) = (at(&ix, "au"), at(&ix, "hg"), at(&ix, "slate"));
        let items = |o: &crate::Outcome| o.candidates.iter().map(|x| x.item).collect::<Vec<_>>();
        // Both rankings put A first: resolved.
        let out = decide_blended(
            &[c(a, 0.9, 0.9), c(b, 0.7, 0.7)],
            &[c(a, 1.2, 0.9), c(b, 1.0, 0.7)],
            &lex_p,
            &p,
            5,
        );
        assert_eq!((out.status, items(&out)), (Status::Resolved, vec![a]));
        // Spelling says A, the blend says B: a question, the blend's choice first.
        let out = decide_blended(
            &[c(a, 0.9, 0.9), c(b, 0.7, 0.7)],
            &[c(b, 1.2, 0.7), c(a, 1.1, 0.9)],
            &lex_p,
            &p,
            5,
        );
        assert_eq!((out.status, items(&out)), (Status::Ambiguous, vec![b, a]));
        // A lexical tie stays a tie however the blend orders it; the blend's
        // order is the order listed.
        let tie = [c(a, 0.8, 0.8), c(b, 0.8, 0.8)];
        let out = decide_blended(
            &tie,
            &[c(b, 1.2, 0.8), c(a, 1.1, 0.8), c(d, 0.3, 0.1)],
            &lex_p,
            &p,
            5,
        );
        assert_eq!((out.status, items(&out)), (Status::Ambiguous, vec![b, a]));
        // The blend's choice is outside the tie: it leads, the tie follows.
        let out = decide_blended(
            &tie,
            &[c(d, 1.3, 0.7), c(b, 1.2, 0.8), c(a, 1.1, 0.8)],
            &lex_p,
            &p,
            5,
        );
        assert_eq!(
            (out.status, items(&out)),
            (Status::Ambiguous, vec![d, b, a])
        );
        // Spelling alone would not have matched at all: never resolved.
        let out = decide_blended(
            &[c(a, 0.4, 0.4)],
            &[c(b, 1.0, 0.7), c(a, 0.9, 0.4)],
            &lex_p,
            &p,
            5,
        );
        assert_eq!((out.status, items(&out)), (Status::Ambiguous, vec![b, a]));
        // An unmatched blend passes through unchanged.
        let out = decide_blended(&tie, &[c(a, 0.5, 0.2)], &lex_p, &p, 5);
        assert_eq!(out.status, Status::Unmatched);
    }

    #[test]
    fn scope_filters_vector_candidates_like_any_other() {
        let ix = index();
        let (t, n) = vectors(&ix);
        let iv = build(&ix, &t, &n);
        let mut q = QueryVectors::new();
        q.insert_label("quicksilver", vec![0.9, 0.1, 0.0, 0.2]);
        let sem = Semantic {
            vectors: &iv,
            queries: &q,
        };
        let s = score_with(
            &ix,
            &Guess::new("quicksilver"),
            &Params::hybrid(),
            Some(&sem),
        );
        let hg = at(&ix, "hg");
        let all = ranked(&ix, &s, &|i| i != hg);
        assert!(all.iter().all(|c| c.item != hg));
        // Context-only items are never candidates.
        assert!(all.iter().all(|c| ix.item(c.item).selectable));
    }

    #[test]
    fn query_texts_lists_names_hints_and_flat_splits_once() {
        let ix = index();
        assert_eq!(
            query_texts(&ix, &Guess::new("gold").under("precious > metal")),
            vec!["gold", "precious", "metal"]
        );
        // Flat: the whole text, then per label sharing a word the matched
        // words and the rest.
        let flat = query_texts(&ix, &Guess::new("gold metal"));
        assert_eq!(flat.len(), 3);
        assert_eq!(flat[0], "gold metal");
        assert!(flat.contains(&"gold".to_string()) && flat.contains(&"metal".to_string()));
        assert_eq!(
            query_texts(&ix, &Guess::any(["gold", "gold"])),
            vec!["gold"]
        );
        assert!(query_texts(&ix, &Guess::new("  ")).is_empty());
    }

    #[test]
    fn the_note_channel_ranks_by_note_vectors_and_falls_back_to_the_label() {
        let ix = index();
        let (t, n) = vectors(&ix);
        let iv = build(&ix, &t, &n);
        // "black glassy volcanic stone"
        let q = [0.0, 0.3, 0.5, 0.9];
        let found = describe_by_vector(&ix, &iv, &q, &|_| true, 3);
        assert_eq!(found[0].item, at(&ix, "obs"));
        assert!(found[0].score > 0.99);
        // Slate has no note: it is ranked by its label's vector, below.
        assert!(found.iter().any(|c| c.item == at(&ix, "slate")));
        let sims = iv.note_sims(&q);
        assert!(sims[at(&ix, "obs")].1);
        assert!(!sims[at(&ix, "slate")].1);
        assert!(sims[at(&ix, "tach")].0.is_nan());
    }

    #[test]
    fn the_router_wants_three_content_words_and_weak_spelling() {
        assert!(is_description_like("black glassy volcanic stone", 0.2, 0.8));
        assert!(!is_description_like(
            "black glassy volcanic stone",
            0.9,
            0.8
        ));
        assert!(!is_description_like("obsidain", 0.1, 0.8));
        assert!(!is_description_like("the gold of it", 0.1, 0.8));
    }

    fn cand(item: usize, lexical: f32, semantic: f32) -> Candidate {
        Candidate {
            item,
            score: 0.5 * lexical + 0.5 * semantic,
            leaf: 0.5 * lexical + 0.5 * semantic,
            context: 0.0,
            via: None,
            alternative: 0,
            lexical,
            semantic,
        }
    }

    #[test]
    fn a_shortlist_merges_by_rank_never_by_score_and_says_why() {
        let name = [cand(1, 0.9, 0.8), cand(2, 0.1, 0.9), cand(3, 0.0, 0.7)];
        let note = [cand(9, 0.0, 0.99), cand(2, 0.0, 0.5), cand(8, 0.0, 0.4)];
        let items = |o: &[Offer]| {
            o.iter()
                .map(|x| (x.candidate.item, x.evidence))
                .collect::<Vec<_>>()
        };
        use Evidence::*;
        assert_eq!(
            items(&shortlist(&name, &note, Shortlist::Interleave, 0.5, 10)),
            vec![
                (1, Lexical),
                (9, NoteVector),
                (2, LabelVector),
                (8, NoteVector),
                (3, LabelVector)
            ]
        );
        assert_eq!(
            items(&shortlist(&name, &note, Shortlist::Name, 0.5, 2)),
            vec![(1, Lexical), (2, LabelVector)]
        );
        assert_eq!(
            items(&shortlist(&name, &note, Shortlist::Note, 0.5, 2)),
            vec![(9, NoteVector), (2, NoteVector)]
        );
        assert_eq!(
            items(&shortlist(
                &name,
                &note,
                Shortlist::Routed { description: true },
                0.5,
                4
            )),
            vec![
                (9, NoteVector),
                (2, NoteVector),
                (1, Lexical),
                (8, NoteVector)
            ]
        );
        assert_eq!(
            items(&shortlist(
                &name,
                &note,
                Shortlist::Routed { description: false },
                0.5,
                4
            )),
            vec![
                (1, Lexical),
                (2, LabelVector),
                (9, NoteVector),
                (3, LabelVector)
            ]
        );
        // One channel empty: the other fills the list.
        assert_eq!(
            items(&shortlist(&name, &[], Shortlist::Interleave, 0.5, 10)).len(),
            3
        );
        assert_eq!(
            items(&shortlist(
                &[],
                &note,
                Shortlist::Routed { description: false },
                0.5,
                10
            ))
            .len(),
            3
        );
    }
}
