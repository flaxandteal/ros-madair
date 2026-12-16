// SPDX-License-Identifier: AGPL-3.0-or-later
//! Scoring a guess against an [`Index`], and deciding what the scores mean.
//!
//! ```text
//! score(candidate) = leaf + λ · context
//! leaf    = best over the candidate's labels of
//!             weight(kind) · (α · lexical(guess, label) + (1 − α) · vector(guess, label))
//! context = best over the candidate's ancestors of  decay(ancestor) · match(hint, ancestor label)
//! ```
//!
//! α = 1 and no vectors is the lexical matcher. With a [`Semantic`] (stored
//! label vectors and the guess's query vectors, see [`crate::vector`]) the
//! leaf is the blend above and an ancestor also matches a hint by vector
//! similarity. A label or a guess text with no vector is scored lexically, at
//! full weight, so a missing vector never costs a candidate anything.
//!
//! A **structured** guess carries its hint beside the name (`under`, free text
//! or an `a > b` path; a path written into the name itself is read the same
//! way). A **flat** guess ("gold metal") is read both whole and split: for a
//! label sharing words with the guess, the shared words are the name and the
//! rest is the hint, blended with the whole-guess reading by how much of the
//! guess the label accounts for (`coverage^β`). A label that accounts for the
//! whole guess gets full context credit, which is what makes identical labels
//! with no hint tie exactly; see [`decide`].
//!
//! This is the term-resolution spike's lexical + hierarchy method
//! (`bench/terms/run.py`, `m_compose` with `mode="lex"`), ported.

use std::collections::HashMap;
use std::rc::Rc;

use crate::index::Index;
use crate::text::{is_stop, pairs};
use crate::vector::Semantic;

/// How an ancestor's match is weighted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Decay {
    /// `γ^(distance − 1)`: a parent counts in full, each further level γ times
    /// the last. The spike's.
    Geometric(f32),
    /// By how much the ancestor narrows the candidate set
    /// ([`Index::narrowing`]), whatever its distance.
    Narrowing,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    /// Weight of the hierarchy context against the leaf.
    pub lambda: f32,
    pub decay: Decay,
    /// Exponent on coverage when blending the split reading of a flat guess.
    pub beta: f32,
    /// The least leaf evidence the top candidate needs for the slot to count as
    /// matched; below it the slot is [`Status::Unmatched`].
    pub accept: f32,
    /// An ancestor whose similarity to the hint is below this gives no context
    /// at all. Without a floor a hint that only LOOKS a little like an ancestor
    /// (shared trigrams, no shared word) separates otherwise tied candidates by
    /// a sliver, and a tie is silently broken on noise. 0 is the spike's
    /// behaviour.
    pub context_floor: f32,
    /// The lexical share of the leaf when a vector channel is present
    /// (`leaf = α · lexical + (1 − α) · vector`). 1.0 = lexical only; ignored
    /// when [`score`] is called without vectors.
    pub alpha: f32,
    /// `None` (the default): a slot resolves only on LEXICAL evidence, however
    /// good the vector match. `Some(t)`: a top candidate whose lexical
    /// evidence is below [`accept`](Self::accept) still counts as matched when
    /// its blended leaf is at least `t`. Exists so the cost of letting vectors
    /// resolve can be measured (`examples/resolve_eval.rs`); see
    /// `docs/design/term-vectors.md` for why it stays off.
    pub accept_vector: Option<f32>,
}

/// The defaults, and where each comes from (`examples/resolve_eval.rs`):
///
/// - `lambda = 0.3`: the design note's starting value. On the spike's queries
///   anything from 0.05 to 1.2 gives much the same result; 0 loses every
///   homonym with a hint.
/// - `decay = Geometric(1.0)` (an ancestor at any distance counts in full): the
///   best of γ ∈ {0.6, 0.8, 1.0} and [`Decay::Narrowing`] on the DEV half of
///   the spike's queries, by one query over narrowing; the two are level on
///   the test half.
/// - `beta = 1.0`: the spike's tuned value with alternative labels.
/// - `accept = 0.6`: on the dev half this refuses 4 of 111 real name guesses
///   and most blind paraphrases, which have no business resolving by name.
/// - `context_floor = 0`: the spike's behaviour; 0.2 to 0.6 each cost homonym
///   accuracy on the dev half.
impl Default for Params {
    fn default() -> Self {
        Params {
            lambda: 0.3,
            decay: Decay::Geometric(1.0),
            beta: 1.0,
            accept: 0.6,
            context_floor: 0.0,
            alpha: 1.0,
            accept_vector: None,
        }
    }
}

impl Params {
    /// The defaults for scoring WITH a vector channel: `alpha = 0.5`,
    /// `lambda = 0.5`, `beta = 2.0`, the values the term-resolution spike tuned
    /// for its sentence-model hybrid with alternative labels (on the dev half
    /// of its queries), re-checked by `examples/resolve_eval.rs`. Acceptance is
    /// unchanged: lexical evidence of at least `accept`.
    pub fn hybrid() -> Self {
        Params {
            lambda: 0.5,
            beta: 2.0,
            alpha: 0.5,
            ..Params::default()
        }
    }
}

/// A guessed name with an optional hierarchy hint.
///
/// Both parts may carry **alternatives**: the caller's own other names for the
/// ONE thing it means (`quicksilver`, `mercury`, `hydrargyrum`), and likewise
/// for what it falls under. Every (name, hint) pair is scored separately and a
/// candidate keeps its best (the maximum, never a sum), so resolution does not
/// depend on the head storing synonyms. The ambiguity rule is applied to the
/// combined result: candidates reached through different alternatives that end
/// up level are a tie like any other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guess {
    /// The name and its alternatives. Never empty.
    pub texts: Vec<String>,
    /// What the thing falls under: free text or a path `a > b` (nearest last),
    /// and alternatives for it. Empty = no hint.
    pub under: Vec<String>,
}

impl Guess {
    pub fn new(text: impl Into<String>) -> Self {
        Guess {
            texts: vec![text.into()],
            under: Vec::new(),
        }
    }
    /// A guess with alternatives. Blank entries are dropped; if nothing is left
    /// the guess is the empty string (which matches nothing).
    pub fn any<S: Into<String>>(texts: impl IntoIterator<Item = S>) -> Self {
        let mut texts: Vec<String> = texts
            .into_iter()
            .map(Into::into)
            .filter(|t: &String| !t.trim().is_empty())
            .collect();
        if texts.is_empty() {
            texts.push(String::new());
        }
        Guess {
            texts,
            under: Vec::new(),
        }
    }
    /// Add an alternative name.
    pub fn or(mut self, text: impl Into<String>) -> Self {
        let text = text.into();
        if !text.trim().is_empty() {
            self.texts.push(text);
        }
        self
    }
    /// Add a hint (call again for an alternative hint).
    pub fn under(mut self, under: impl Into<String>) -> Self {
        let under = under.into();
        if !under.trim().is_empty() {
            self.under.push(under);
        }
        self
    }
}

/// The name, the hint segments (nearest last) and the whole text of a guess;
/// `None` segments means the guess is flat.
struct Parsed {
    leaf: String,
    segments: Option<Vec<String>>,
    flat: String,
}

fn split_path(s: &str) -> Vec<String> {
    s.split('>')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect()
}

fn parse(text: &str, under: Option<&str>) -> Parsed {
    if let Some(under) = under {
        // A path in the name as well as a hint: the name's own leading segments
        // are further hint, nearer than `under`.
        let mut own = split_path(text);
        let leaf = own.pop().unwrap_or_default();
        let mut segments = split_path(under);
        segments.extend(own);
        return Parsed {
            flat: format!("{text} {under}"),
            leaf,
            segments: Some(segments),
        };
    }
    if text.contains('>') {
        let mut parts = split_path(text);
        let leaf = parts.pop().unwrap_or_default();
        return Parsed {
            flat: text.replace('>', " "),
            leaf,
            segments: Some(parts),
        };
    }
    Parsed {
        leaf: text.to_string(),
        segments: None,
        flat: text.to_string(),
    }
}

/// Per item: the total, its two parts, which of the item's labels gave the
/// leaf (`u32::MAX` when nothing matched) and which of the guess's alternative
/// names it was reached through.
pub struct Scores {
    pub score: Vec<f32>,
    pub leaf: Vec<f32>,
    pub context: Vec<f32>,
    pub via: Vec<u32>,
    pub alternative: Vec<u32>,
    /// The LEXICAL grounding of the leaf: what the leaf would be on spelling
    /// alone. Equal to `leaf` without vectors. Acceptance is judged on this.
    pub lexical: Vec<f32>,
    /// The vector similarity of the label that gave the leaf (weighted like
    /// it); 0 without vectors or where that label has none.
    pub semantic: Vec<f32>,
}

struct Work<'a> {
    index: &'a Index,
    params: &'a Params,
    semantic: Option<&'a Semantic<'a>>,
    lex: HashMap<String, Rc<Vec<f32>>>,
    sem: HashMap<String, Option<Rc<Vec<f32>>>>,
    context: HashMap<String, Rc<Vec<f32>>>,
}

/// What [`Work::leaf`] gives per item.
struct Leaf {
    leaf: Vec<f32>,
    via: Vec<u32>,
    lexical: Vec<f32>,
    semantic: Vec<f32>,
}

impl<'a> Work<'a> {
    fn lex(&mut self, text: &str) -> Rc<Vec<f32>> {
        if let Some(v) = self.lex.get(text) {
            return v.clone();
        }
        let v = Rc::new(self.index.lex.score(text));
        self.lex.insert(text.to_string(), v.clone());
        v
    }

    /// Per label string: the vector similarity of `text` (clamped to
    /// `[0, 1]`; NaN where the string has no vector). `None` without a vector
    /// channel or when `text` itself has no query vector.
    fn sem(&mut self, text: &str) -> Option<Rc<Vec<f32>>> {
        let semantic = self.semantic?;
        if let Some(v) = self.sem.get(text) {
            return v.clone();
        }
        let v = semantic
            .queries
            .label(text)
            .map(|q| Rc::new(semantic.vectors.label_sims(q)));
        self.sem.insert(text.to_string(), v.clone());
        v
    }

    /// [`sem`](Self::sem) for one label string, without scoring every string
    /// when `text` has not been scored against all of them already (a flat
    /// guess's split readings each need one label only).
    fn sem_one(&mut self, text: &str, string: usize) -> Option<f32> {
        let semantic = self.semantic?;
        if let Some(v) = self.sem.get(text) {
            return v.as_ref().map(|v| v[string]);
        }
        semantic
            .queries
            .label(text)
            .map(|q| semantic.vectors.label_sim(string, q))
    }

    /// The blend for one label string: `α · lexical + (1 − α) · vector`, or
    /// the lexical score alone where there is no vector.
    fn blend(&self, lex: f32, sem: Option<f32>) -> f32 {
        match sem {
            Some(v) if !v.is_nan() => self.params.alpha * lex + (1.0 - self.params.alpha) * v,
            _ => lex,
        }
    }

    /// Per item: its best label's weighted evidence for `text`, and which label.
    fn leaf(&mut self, text: &str) -> Leaf {
        let s = self.lex(text);
        let sem = self.sem(text);
        let n = self.index.len();
        let mut out = Leaf {
            leaf: vec![0f32; n],
            via: vec![u32::MAX; n],
            lexical: vec![0f32; n],
            semantic: vec![0f32; n],
        };
        for i in 0..n {
            for e in &self.index.entries[i] {
                let lx = e.weight * s[e.string as usize];
                if lx > out.lexical[i] {
                    out.lexical[i] = lx;
                }
                let sv = sem.as_ref().map(|v| v[e.string as usize]);
                let v = e.weight * self.blend(s[e.string as usize], sv);
                if v > out.leaf[i] {
                    out.leaf[i] = v;
                    out.via[i] = e.label;
                    out.semantic[i] = match sv {
                        Some(x) if !x.is_nan() => e.weight * x,
                        _ => 0.0,
                    };
                }
            }
        }
        out
    }

    /// Per item: the best decayed match of `text` among its ancestors' labels.
    /// An ancestor matches by similarity to its label or, a little weaker, by
    /// containing the hint's content words.
    fn context(&mut self, text: &str) -> Rc<Vec<f32>> {
        if let Some(v) = self.context.get(text) {
            return v.clone();
        }
        let n = self.index.len();
        let s = self.lex(text);
        let sem = self.sem(text);
        let contain = self.index.lex.contain(text);
        // An item's context label: its preferred labels (weight 1), or every
        // label it has when none is preferred.
        let mut own = vec![0f32; n];
        for (best, entries) in own.iter_mut().zip(&self.index.entries) {
            let any_preferred = entries.iter().any(|e| e.weight >= 1.0);
            for e in entries {
                if any_preferred && e.weight < 1.0 {
                    continue;
                }
                let mut v = s[e.string as usize].max(0.9 * contain[e.string as usize]);
                // With vectors an ancestor also matches the hint by meaning.
                if let Some(sv) = sem.as_ref().map(|x| x[e.string as usize]) {
                    if !sv.is_nan() && sv > v {
                        v = sv;
                    }
                }
                if v > *best {
                    *best = v;
                }
            }
        }
        let mut out = vec![0f32; n];
        for (i, slot) in out.iter_mut().enumerate() {
            let mut best = 0f32;
            for a in self.index.ancestors(i) {
                let sim = own[a.item as usize];
                if sim <= 0.0 || sim < self.params.context_floor {
                    continue;
                }
                let w = match self.params.decay {
                    Decay::Geometric(gamma) => gamma.powi(a.distance as i32 - 1),
                    Decay::Narrowing => self.index.narrowing(a.item as usize),
                };
                if w * sim > best {
                    best = w * sim;
                }
            }
            *slot = best;
        }
        let out = Rc::new(out);
        self.context.insert(text.to_string(), out.clone());
        out
    }
}

/// Score every item of `index` for `guess`: each (name, hint) pair of its
/// alternatives separately, keeping each item's best. Lexical only.
pub fn score(index: &Index, guess: &Guess, params: &Params) -> Scores {
    score_with(index, guess, params, None)
}

/// [`score`], with a vector channel when `semantic` is given: the leaf is the
/// `α` blend of lexical and vector evidence and an ancestor matches a hint by
/// either. `semantic.queries` should hold a vector for every text
/// [`crate::vector::query_texts`] lists for this guess; a text without one is
/// scored lexically.
pub fn score_with(
    index: &Index,
    guess: &Guess,
    params: &Params,
    semantic: Option<&Semantic<'_>>,
) -> Scores {
    let mut work = Work {
        index,
        params,
        semantic,
        lex: HashMap::new(),
        sem: HashMap::new(),
        context: HashMap::new(),
    };
    let n = index.len();
    let mut best = Scores {
        score: vec![0.0; n],
        leaf: vec![0.0; n],
        context: vec![0.0; n],
        via: vec![u32::MAX; n],
        alternative: vec![0; n],
        lexical: vec![0.0; n],
        semantic: vec![0.0; n],
    };
    let hints: Vec<Option<&str>> = if guess.under.is_empty() {
        vec![None]
    } else {
        guess.under.iter().map(|u| Some(u.as_str())).collect()
    };
    for (t, text) in guess.texts.iter().enumerate() {
        for hint in &hints {
            let one = score_one(&mut work, text, *hint);
            for i in 0..n {
                // Strictly better only: on a level score the earlier
                // alternative (the caller's first choice) is the one reported.
                if one.score[i] > best.score[i] {
                    best.score[i] = one.score[i];
                    best.leaf[i] = one.leaf[i];
                    best.context[i] = one.context[i];
                    best.via[i] = one.via[i];
                    best.alternative[i] = t as u32;
                    best.lexical[i] = one.lexical[i];
                    best.semantic[i] = one.semantic[i];
                }
            }
        }
    }
    best
}

struct One {
    score: Vec<f32>,
    leaf: Vec<f32>,
    context: Vec<f32>,
    via: Vec<u32>,
    lexical: Vec<f32>,
    semantic: Vec<f32>,
}

/// The content words of a flat guess as `(surface, stem)`, or every word when
/// all are stop words.
pub(crate) fn content_pairs(flat: &str) -> Vec<(String, String)> {
    let all = pairs(flat);
    let words: Vec<(String, String)> = all.iter().filter(|p| !is_stop(&p.1)).cloned().collect();
    if words.is_empty() {
        all
    } else {
        words
    }
}

/// Every text one (name, hint) reading compares with labels: the name, each
/// hint segment, and for a flat guess the name/hint split per label sharing a
/// word with it. `f` is called once per text (repeats included).
pub(crate) fn reading_texts(
    index: &Index,
    text: &str,
    under: Option<&str>,
    f: &mut dyn FnMut(&str),
) {
    let parsed = parse(text, under);
    if let Some(segments) = &parsed.segments {
        f(&parsed.leaf);
        for seg in segments {
            f(seg);
        }
        return;
    }
    f(&parsed.flat);
    let words = content_pairs(&parsed.flat);
    if words.is_empty() {
        return;
    }
    let stems: Vec<&str> = words.iter().map(|p| p.1.as_str()).collect();
    for j in index.lex.sharing_any(stems.iter().copied()) {
        if !index.owners.contains_key(&j) {
            continue;
        }
        let mut matched: Vec<&str> = Vec::new();
        let mut residual: Vec<&str> = Vec::new();
        for p in &words {
            if index.lex.has_token(j as usize, &p.1) {
                matched.push(&p.0);
            } else {
                residual.push(&p.0);
            }
        }
        f(&matched.join(" "));
        if !residual.is_empty() {
            f(&residual.join(" "));
        }
    }
}

fn score_one(work: &mut Work<'_>, text: &str, under: Option<&str>) -> One {
    let index = work.index;
    let params = work.params;
    let n = index.len();
    let parsed = parse(text, under);
    let lambda = params.lambda;

    if let Some(segments) = &parsed.segments {
        let l = work.leaf(&parsed.leaf);
        let mut context = vec![0f32; n];
        if !segments.is_empty() {
            for seg in segments {
                let c = work.context(seg);
                for i in 0..n {
                    context[i] += c[i];
                }
            }
            for v in &mut context {
                *v /= segments.len() as f32;
            }
        }
        let score = (0..n).map(|i| l.leaf[i] + lambda * context[i]).collect();
        return One {
            score,
            leaf: l.leaf,
            context,
            via: l.via,
            lexical: l.lexical,
            semantic: l.semantic,
        };
    }

    // Flat: the whole-guess reading first. Lexically it has no context (the
    // guess is all name); with vectors the whole guess is also compared with
    // the ancestors, as the spike's hybrid did.
    let base = work.leaf(&parsed.flat);
    let context0: Rc<Vec<f32>> = if work.semantic.is_some() {
        work.context(&parsed.flat)
    } else {
        Rc::new(vec![0f32; n])
    };
    let mut leaf = base.leaf.clone();
    let mut via = base.via.clone();
    let mut lexical = base.lexical.clone();
    let mut semantic = base.semantic.clone();
    let mut context = (*context0).clone();
    let mut score: Vec<f32> = (0..n).map(|i| leaf[i] + lambda * context[i]).collect();
    // … then, per label sharing a content word with the guess, the split reading.
    let words = content_pairs(&parsed.flat);
    if words.is_empty() {
        return One {
            score,
            leaf,
            context,
            via,
            lexical,
            semantic,
        };
    }
    let stems: Vec<&str> = words.iter().map(|p| p.1.as_str()).collect();
    for j in index.lex.sharing_any(stems.iter().copied()) {
        let Some(owners) = index.owners.get(&j) else {
            continue;
        };
        let mut matched: Vec<&str> = Vec::new();
        let mut residual: Vec<&str> = Vec::new();
        for p in &words {
            if index.lex.has_token(j as usize, &p.1) {
                matched.push(&p.0);
            } else {
                residual.push(&p.0);
            }
        }
        let coverage = (matched.len() as f32 / words.len() as f32).powf(params.beta);
        let name_text = matched.join(" ");
        let lx = work.lex(&name_text)[j as usize];
        let sv = work.sem_one(&name_text, j as usize);
        let name = work.blend(lx, sv);
        let sem_part = match sv {
            Some(x) if !x.is_nan() => x,
            _ => 0.0,
        };
        let hint = if residual.is_empty() {
            None
        } else {
            Some(work.context(&residual.join(" ")))
        };
        for o in owners {
            let i = o.item as usize;
            // Nothing left over to be a hint: full context credit.
            let c = hint.as_ref().map_or(1.0, |h| h[i]);
            let lf = coverage * name * o.weight + (1.0 - coverage) * base.leaf[i];
            let cx = coverage * c + (1.0 - coverage) * context0[i];
            if lf + lambda * cx > score[i] {
                score[i] = lf + lambda * cx;
                leaf[i] = lf;
                context[i] = cx;
                via[i] = o.label;
                lexical[i] = coverage * lx * o.weight + (1.0 - coverage) * base.lexical[i];
                semantic[i] = coverage * sem_part * o.weight + (1.0 - coverage) * base.semantic[i];
            }
        }
    }
    One {
        score,
        leaf,
        context,
        via,
        lexical,
        semantic,
    }
}

/// One scored candidate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Candidate {
    pub item: usize,
    pub score: f32,
    pub leaf: f32,
    pub context: f32,
    /// Index into the item's labels of the label that matched, if any.
    pub via: Option<usize>,
    /// Index into the guess's alternative names of the one that reached it.
    pub alternative: usize,
    /// The lexical grounding of `leaf` (equal to it without vectors).
    pub lexical: f32,
    /// The vector similarity behind `leaf` (0 without vectors).
    pub semantic: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// One candidate stands alone at the top, with enough leaf evidence.
    Resolved,
    /// Two or more candidates tie exactly: the same leaf evidence and no hint
    /// separating them. All of them are returned; none is picked.
    Ambiguous,
    /// Nothing matched well enough. The nearest candidates are returned.
    Unmatched,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub status: Status,
    /// `Resolved`: the one candidate. `Ambiguous`: every tied candidate.
    /// `Unmatched`: the nearest, best first, up to the limit asked for.
    pub candidates: Vec<Candidate>,
}

/// Two scores closer than this are a tie.
pub const TIE_EPS: f32 = 1e-6;
/// Candidates tied on the total must also agree on the leaf within this.
pub const TIE_LEAF_SLACK: f32 = 0.02;

/// The candidates in scope, best first (ties by item order), down to those
/// scoring above zero.
pub fn ranked(index: &Index, scores: &Scores, in_scope: &dyn Fn(usize) -> bool) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = (0..index.len())
        .filter(|&i| scores.score[i] > 0.0 && index.item(i).selectable && in_scope(i))
        .map(|i| Candidate {
            item: i,
            score: scores.score[i],
            leaf: scores.leaf[i],
            context: scores.context[i],
            via: (scores.via[i] != u32::MAX).then_some(scores.via[i] as usize),
            alternative: scores.alternative[i] as usize,
            lexical: scores.lexical[i],
            semantic: scores.semantic[i],
        })
        .collect();
    out.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.item.cmp(&b.item))
    });
    out
}

/// Turn a ranking into an outcome.
///
/// **The ambiguity rule.** The candidates whose total is within [`TIE_EPS`] of
/// the top AND whose leaf evidence is the top's (within [`TIE_LEAF_SLACK`]) are
/// a tie. A tie of two or more is [`Status::Ambiguous`] and all of them are
/// returned: the server never picks among them. No score margin is used; a
/// near miss is not a tie.
///
/// **Acceptance** is judged on the top candidate's LEXICAL evidence
/// ([`Candidate::lexical`]; the whole leaf when there are no vectors): below
/// [`Params::accept`] the slot is [`Status::Unmatched`], however close the
/// vector match, unless [`Params::accept_vector`] says otherwise. Vectors
/// change the ORDER of candidates, never whether a guess is taken as settled.
pub fn decide_ranked(ranked: &[Candidate], params: &Params, limit: usize) -> Outcome {
    let Some(top) = ranked.first() else {
        return Outcome {
            status: Status::Unmatched,
            candidates: Vec::new(),
        };
    };
    let accepted =
        top.lexical >= params.accept || params.accept_vector.is_some_and(|t| top.leaf >= t);
    if !accepted {
        return Outcome {
            status: Status::Unmatched,
            candidates: ranked.iter().take(limit).copied().collect(),
        };
    }
    let tied: Vec<Candidate> = ranked
        .iter()
        .take_while(|c| c.score >= top.score - TIE_EPS)
        .filter(|c| c.leaf >= top.leaf - TIE_LEAF_SLACK)
        .copied()
        .collect();
    if tied.len() > 1 {
        Outcome {
            status: Status::Ambiguous,
            candidates: tied,
        }
    } else {
        Outcome {
            status: Status::Resolved,
            candidates: vec![*top],
        }
    }
}

/// Score `guess`, keep the candidates `in_scope`, and decide.
pub fn resolve(
    index: &Index,
    guess: &Guess,
    params: &Params,
    in_scope: &dyn Fn(usize) -> bool,
    limit: usize,
) -> Outcome {
    let scores = score(index, guess, params);
    decide_ranked(&ranked(index, &scores, in_scope), params, limit)
}

/// The description channel: rank the candidates in scope by BM25 of `text`
/// against their scope notes. `None` when the index carries no notes at all;
/// the caller must then say so instead of guessing. A description never
/// resolves a slot by itself: the result is always a list to choose from.
pub fn describe(
    index: &Index,
    text: &str,
    in_scope: &dyn Fn(usize) -> bool,
    limit: usize,
) -> Option<Vec<Candidate>> {
    let notes = index.notes.as_ref()?;
    let s = notes.score(text);
    let mut out: Vec<Candidate> = (0..index.len())
        .filter(|&i| s[i] > 0.0 && index.item(i).selectable && in_scope(i))
        .map(|i| Candidate {
            item: i,
            score: s[i],
            leaf: 0.0,
            context: 0.0,
            via: None,
            alternative: 0,
            lexical: 0.0,
            semantic: 0.0,
        })
        .collect();
    out.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.item.cmp(&b.item))
    });
    out.truncate(limit);
    Some(out)
}
