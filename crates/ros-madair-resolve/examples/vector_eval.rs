// SPDX-License-Identifier: AGPL-3.0-or-later
//! Measure the VECTOR channel on the term-resolution spike's vocabulary,
//! schema and queries (`bench/terms/`): the same data and metrics as
//! `resolve_eval.rs`, with and without vectors.
//!
//! This crate holds no model, so the measurement is three steps
//! (`bench/terms/vectors_eval.sh` runs them):
//!
//! ```text
//! # 1. every string and query text that needs a vector
//! cargo run --release -p ros-madair-resolve --example vector_eval -- texts <texts.tsv>
//! # 2. vectors for them: label and note strings from a head's
//! #    terms_vectors.parquet where it has them, the rest (and all query
//! #    texts) from the model
//! cargo run --release -p ros-madair-mcp --features vectors --example term_vectors_dump -- \
//!     <model dir> <texts.tsv> <vectors.tsv> --head <head dir>
//! # 3. the tables
//! cargo run --release -p ros-madair-resolve --example vector_eval -- run <vectors.tsv>
//! ```
//!
//! Two kinds of table:
//!
//! - **ranking**: where the right item ranks, pessimistically, as the spike
//!   counted (top-1 / top-5 / top-10), per channel;
//! - **offered**: what a server would send back. `resolved` right or wrong (a
//!   wrong one is SILENT: nothing tells the caller), `ambiguous` with or
//!   without the right item among the tied, or `unmatched` with a shortlist;
//!   `@k` = the right item is the resolution or within the first k offered.
//!   A bare homonym is right only when it comes back ambiguous with a sense
//!   in the list: resolving it to one sense is a silent pick, counted wrong.

#[path = "resolve_eval.rs"]
#[allow(dead_code)]
mod base;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use base::{
    build, concept_queries, group_of, guess_of, is_bare, load_concepts, load_schema, rank_of,
    schema_queries, Query, Row,
};
use ros_madair_resolve::{
    decide_blended, decide_ranked, describe, describe_by_vector, is_description_like, query_texts,
    ranked, score, score_with, shortlist, Candidate, Index, IndexVectors, LabelKind, Params,
    QueryVectors, Scores, Semantic, Shortlist, Status,
};

/// How many candidates an unmatched slot lists (the server's cap).
const CAP: usize = 20;
/// The spike's router threshold for its hybrid with alternative labels.
const TAU: f32 = 0.8;

fn bench_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/terms")
}

/// The flat text of a query, as the spike's note channel read it.
fn flat_of(q: &Query) -> String {
    match &q.ctx {
        Some(ctx) => format!("{} {}", q.q, ctx),
        None => q.q.replace('/', " "),
    }
}

// ---------------------------------------------------------------- step 1

fn write_texts(out: &Path) {
    let dir = bench_dir();
    let mut seen: BTreeSet<(char, String)> = BTreeSet::new();
    let mut add = |kind: char, text: &str| {
        if !text.trim().is_empty() {
            seen.insert((kind, text.to_string()));
        }
    };
    let rows = load_concepts(&dir);
    let plain = build(&rows, false, false, LabelKind::Alternative);
    let alt = build(&rows, true, false, LabelKind::Alternative);
    let queries = concept_queries(&dir, &rows, &plain);
    let srows = load_schema(&dir);
    let s_plain = build(&srows, false, false, LabelKind::Alias);
    let s_full = build(&srows, true, true, LabelKind::Alias);
    let squeries = schema_queries(&dir, &srows, &s_plain);
    for (indexes, rows, queries) in [
        (vec![&plain, &alt], &rows, &queries),
        (vec![&s_plain, &s_full], &srows, &squeries),
    ] {
        for ix in &indexes {
            for s in ix.strings() {
                add('L', s);
            }
        }
        for r in rows.iter() {
            add('N', &r.note);
        }
        for q in queries.iter() {
            let guess = guess_of(q);
            for ix in &indexes {
                for t in query_texts(ix, &guess) {
                    add('Q', &t);
                }
            }
            add('D', &flat_of(q));
        }
    }
    let mut f = std::io::BufWriter::new(std::fs::File::create(out).expect("create texts file"));
    let mut counts: BTreeMap<char, usize> = BTreeMap::new();
    for (kind, text) in &seen {
        *counts.entry(*kind).or_default() += 1;
        writeln!(f, "{kind}\t{}", serde_json::to_string(text).unwrap()).unwrap();
    }
    eprintln!(
        "{}: {} label strings (L), {} notes (N), {} label-channel query texts (Q), {} note-channel query texts (D)",
        out.display(),
        counts.get(&'L').unwrap_or(&0),
        counts.get(&'N').unwrap_or(&0),
        counts.get(&'Q').unwrap_or(&0),
        counts.get(&'D').unwrap_or(&0)
    );
}

// ---------------------------------------------------------------- step 3: data

#[derive(Default)]
struct Dump {
    label: HashMap<String, Vec<i8>>,
    note: HashMap<String, Vec<i8>>,
    q: HashMap<String, Vec<f32>>,
    d: HashMap<String, Vec<f32>>,
    header: Vec<String>,
    dim: usize,
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).expect("hex"))
        .collect()
}

fn load_dump(path: &Path) -> Dump {
    let mut dump = Dump::default();
    let f = std::io::BufReader::new(std::fs::File::open(path).expect("vectors file"));
    for line in f.lines() {
        let line = line.expect("read");
        if let Some(h) = line.strip_prefix('#') {
            dump.header.push(h.trim().to_string());
            continue;
        }
        let mut parts = line.splitn(3, '\t');
        let (Some(kind), Some(text), Some(hex)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let text: String = serde_json::from_str(text).expect("json text");
        let bytes = unhex(hex);
        match kind {
            "L" | "N" => {
                let v: Vec<i8> = bytes.iter().map(|b| *b as i8).collect();
                dump.dim = v.len();
                if kind == "L" {
                    dump.label.insert(text, v);
                } else {
                    dump.note.insert(text, v);
                }
            }
            _ => {
                let v: Vec<f32> = bytes
                    .chunks_exact(4)
                    .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                    .collect();
                if kind == "Q" {
                    dump.q.insert(text, v);
                } else {
                    dump.d.insert(text, v);
                }
            }
        }
    }
    dump
}

struct World<'a> {
    index: &'a Index,
    vectors: IndexVectors,
    queries: &'a [Query],
    dump: &'a Dump,
}

impl<'a> World<'a> {
    fn new(index: &'a Index, queries: &'a [Query], dump: &'a Dump) -> Self {
        let vectors = IndexVectors::build(
            index,
            dump.dim,
            &|s| dump.label.get(s).map(Vec::as_slice),
            &|s| dump.note.get(s).map(Vec::as_slice),
        );
        World {
            index,
            vectors,
            queries,
            dump,
        }
    }

    fn query_vectors(&self, q: &Query) -> QueryVectors {
        let mut qv = QueryVectors::new();
        for t in query_texts(self.index, &guess_of(q)) {
            if let Some(v) = self.dump.q.get(&t) {
                qv.insert_label(t, v.clone());
            }
        }
        qv
    }

    fn hybrid(&self, q: &Query, params: &Params) -> Scores {
        let qv = self.query_vectors(q);
        let sem = Semantic {
            vectors: &self.vectors,
            queries: &qv,
        };
        score_with(self.index, &guess_of(q), params, Some(&sem))
    }

    fn lexical(&self, q: &Query, params: &Params) -> Scores {
        score(self.index, &guess_of(q), params)
    }

    fn note_vector(&self, q: &Query, limit: usize) -> Vec<Candidate> {
        match self.dump.d.get(&flat_of(q)) {
            Some(v) => describe_by_vector(self.index, &self.vectors, v, &|_| true, limit),
            None => Vec::new(),
        }
    }

    fn note_bm25(&self, q: &Query, limit: usize) -> Vec<Candidate> {
        describe(self.index, &flat_of(q), &|_| true, limit).unwrap_or_default()
    }
}

// ---------------------------------------------------------------- ranking tables

#[derive(Default, Clone, Copy)]
struct Hits {
    n: usize,
    top1: usize,
    top5: usize,
    top10: usize,
}

impl Hits {
    fn add(&mut self, rank: usize) {
        self.n += 1;
        self.top1 += (rank <= 1) as usize;
        self.top5 += (rank <= 5) as usize;
        self.top10 += (rank <= 10) as usize;
    }
    fn cell(&self) -> String {
        if self.n == 0 {
            return "-".into();
        }
        let f = |x: usize| x as f64 / self.n as f64;
        format!(
            "{:.2} / {:.2} / {:.2}",
            f(self.top1),
            f(self.top5),
            f(self.top10)
        )
    }
}

/// Rank of the first target in a list (1-based; `usize::MAX` if absent).
fn list_rank(list: &[usize], targets: &[usize]) -> usize {
    list.iter()
        .position(|i| targets.contains(i))
        .map_or(usize::MAX, |p| p + 1)
}

/// Pessimistic rank over a dense score vector; a bare homonym counts as
/// rank 1 when a sense is at the top.
fn dense_rank(scores: &[f32], q: &Query) -> usize {
    rank_of(scores, &q.targets)
}

fn scores_of(cands: &[Candidate], n: usize) -> Vec<f32> {
    let mut s = vec![0f32; n];
    for c in cands {
        s[c.item] = c.score;
    }
    s
}

#[derive(Clone, Copy, PartialEq)]
enum Half {
    All,
    Dev,
    Test,
}

fn keep(q: &Query, half: Half) -> bool {
    match half {
        Half::All => true,
        Half::Dev => q.dev,
        Half::Test => !q.dev,
    }
}

type Ranker<'a> = Box<dyn Fn(&Query) -> usize + 'a>;

fn rankers<'a>(
    w: &'a World<'a>,
    lexical: Params,
    hybrid: Params,
) -> Vec<(&'static str, Ranker<'a>)> {
    let n = w.index.len();
    vec![
        (
            "lexical + hierarchy (no vectors)",
            Box::new(move |q| dense_rank(&w.lexical(q, &lexical).score, q)),
        ),
        (
            "hybrid: lexical + label vectors + hierarchy",
            Box::new(move |q| dense_rank(&w.hybrid(q, &hybrid).score, q)),
        ),
        (
            "notes by BM25 (no vectors)",
            Box::new(move |q| dense_rank(&scores_of(&w.note_bm25(q, n), n), q)),
        ),
        (
            "note vectors",
            Box::new(move |q| dense_rank(&scores_of(&w.note_vector(q, n), n), q)),
        ),
        (
            "routed: hybrid, else note vectors (spike's router)",
            Box::new(move |q| {
                let s = w.hybrid(q, &hybrid);
                let top = ranked(w.index, &s, &|_| true)
                    .first()
                    .map_or(0.0, |c| c.lexical);
                if is_description_like(&flat_of(q), top, TAU) {
                    dense_rank(&scores_of(&w.note_vector(q, n), n), q)
                } else {
                    dense_rank(&s.score, q)
                }
            }),
        ),
    ]
}

fn ranking_table(
    title: &str,
    w: &World,
    lexical: Params,
    hybrid: Params,
    by: &dyn Fn(&Query) -> String,
    half: Half,
) {
    let methods = rankers(w, lexical, hybrid);
    let mut keys: Vec<String> = Vec::new();
    let mut table: Vec<BTreeMap<String, Hits>> = vec![BTreeMap::new(); methods.len()];
    for q in w.queries.iter().filter(|q| keep(q, half)) {
        let key = by(q);
        if !keys.contains(&key) {
            keys.push(key.clone());
        }
        for (m, (_, f)) in methods.iter().enumerate() {
            table[m].entry(key.clone()).or_default().add(f(q));
        }
    }
    println!("### {title}\n");
    println!("top-1 / top-5 / top-10, pessimistic rank.\n");
    print!("| method |");
    for k in &keys {
        print!(" {k} ({}) |", table[0][k].n);
    }
    println!();
    print!("|---|");
    for _ in &keys {
        print!("---:|");
    }
    println!();
    for (m, (name, _)) in methods.iter().enumerate() {
        print!("| {name} |");
        for k in &keys {
            print!(" {} |", table[m][k].cell());
        }
        println!();
    }
    println!();
}

// ---------------------------------------------------------------- offered tables

/// How a server decides and what it lists.
#[derive(Clone, Copy)]
struct Mode {
    name: &'static str,
    /// Decide on hybrid scores (else on lexical scores).
    hybrid_decision: bool,
    /// How an unmatched slot's list is made; `None` = today's lexical ranking.
    list: Option<ListHow>,
    accept_vector: Option<f32>,
    /// Resolve only where spelling alone agrees (`decide_blended`).
    agree: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum ListHow {
    Name,
    Interleave,
    Routed,
    RoutedMixed,
}

#[derive(Default, Clone, Copy)]
struct Offered {
    n: usize,
    resolved_right: usize,
    resolved_wrong: usize,
    ambiguous_with: usize,
    ambiguous_without: usize,
    unmatched: usize,
    at1: usize,
    at5: usize,
    at10: usize,
    at20: usize,
}

fn offer(
    w: &World,
    q: &Query,
    mode: &Mode,
    lexical: &Params,
    hybrid: &Params,
) -> (Status, Vec<usize>) {
    let (decide_scores, decide_params) = if mode.hybrid_decision {
        (
            w.hybrid(q, hybrid),
            Params {
                accept_vector: mode.accept_vector,
                ..*hybrid
            },
        )
    } else {
        (w.lexical(q, lexical), *lexical)
    };
    let all = ranked(w.index, &decide_scores, &|_| true);
    let outcome = if mode.agree {
        let spelt = ranked(w.index, &w.lexical(q, lexical), &|_| true);
        decide_blended(&spelt, &all, lexical, &decide_params, CAP)
    } else {
        decide_ranked(&all, &decide_params, CAP)
    };
    match outcome.status {
        Status::Resolved | Status::Ambiguous => (
            outcome.status,
            outcome.candidates.iter().map(|c| c.item).collect(),
        ),
        Status::Unmatched => {
            let Some(how) = mode.list else {
                return (
                    Status::Unmatched,
                    all.iter().take(CAP).map(|c| c.item).collect(),
                );
            };
            // The name channel of a shortlist is always the hybrid ranking.
            let names = if mode.hybrid_decision {
                all
            } else {
                ranked(w.index, &w.hybrid(q, hybrid), &|_| true)
            };
            let notes = w.note_vector(q, CAP);
            let description =
                is_description_like(&flat_of(q), names.first().map_or(0.0, |c| c.lexical), TAU);
            let policy = match how {
                ListHow::Name => Shortlist::Name,
                ListHow::Interleave => Shortlist::Interleave,
                ListHow::Routed => {
                    if description {
                        Shortlist::Note
                    } else {
                        Shortlist::Name
                    }
                }
                ListHow::RoutedMixed => Shortlist::Routed { description },
            };
            let list = shortlist(&names, &notes, policy, hybrid.alpha, CAP);
            (
                Status::Unmatched,
                list.iter().map(|o| o.candidate.item).collect(),
            )
        }
    }
}

fn tally(
    w: &World,
    mode: &Mode,
    lexical: &Params,
    hybrid: &Params,
    by: &dyn Fn(&Query) -> String,
    half: Half,
) -> (Vec<String>, BTreeMap<String, Offered>) {
    let mut keys = Vec::new();
    let mut out: BTreeMap<String, Offered> = BTreeMap::new();
    for q in w.queries.iter().filter(|q| keep(q, half)) {
        let key = by(q);
        if !keys.contains(&key) {
            keys.push(key.clone());
        }
        let (status, list) = offer(w, q, mode, lexical, hybrid);
        let o = out.entry(key).or_default();
        o.n += 1;
        let rank = list_rank(&list, &q.targets);
        let bare = is_bare(&q.cls);
        let mut credit = rank;
        match status {
            Status::Resolved => {
                if rank == 1 && !bare {
                    o.resolved_right += 1;
                } else {
                    // A wrong item, or one sense of a bare homonym picked silently.
                    o.resolved_wrong += 1;
                    credit = usize::MAX;
                }
            }
            Status::Ambiguous => {
                if rank != usize::MAX {
                    o.ambiguous_with += 1;
                    if bare {
                        // The right outcome for a bare homonym.
                        credit = 1;
                    }
                } else {
                    o.ambiguous_without += 1;
                }
            }
            Status::Unmatched => o.unmatched += 1,
        }
        o.at1 += (credit <= 1) as usize;
        o.at5 += (credit <= 5) as usize;
        o.at10 += (credit <= 10) as usize;
        o.at20 += (credit <= 20) as usize;
    }
    (keys, out)
}

fn offered_table(
    title: &str,
    w: &World,
    modes: &[Mode],
    lexical: &Params,
    hybrid: &Params,
    by: &dyn Fn(&Query) -> String,
    half: Half,
) {
    println!("### {title}\n");
    println!("Per cell: resolved right / RESOLVED WRONG (silent) / ambiguous with the right item / ambiguous without / unmatched; then offered@1 / @5 / @10.\n");
    let tallies: Vec<(Vec<String>, BTreeMap<String, Offered>)> = modes
        .iter()
        .map(|m| tally(w, m, lexical, hybrid, by, half))
        .collect();
    let keys = &tallies[0].0;
    print!("| class (n) |");
    for m in modes {
        print!(" {} |", m.name);
    }
    println!();
    print!("|---|");
    for _ in modes {
        print!("---|");
    }
    println!();
    let mut totals = vec![Offered::default(); modes.len()];
    for k in keys {
        print!("| {k} ({}) |", tallies[0].1[k].n);
        for (m, t) in tallies.iter().enumerate() {
            let o = t.1[k];
            print!(
                " {} / **{}** / {} / {} / {}; {:.2} / {:.2} / {:.2} |",
                o.resolved_right,
                o.resolved_wrong,
                o.ambiguous_with,
                o.ambiguous_without,
                o.unmatched,
                o.at1 as f64 / o.n as f64,
                o.at5 as f64 / o.n as f64,
                o.at10 as f64 / o.n as f64
            );
            let tot = &mut totals[m];
            tot.n += o.n;
            tot.resolved_right += o.resolved_right;
            tot.resolved_wrong += o.resolved_wrong;
            tot.ambiguous_with += o.ambiguous_with;
            tot.ambiguous_without += o.ambiguous_without;
            tot.unmatched += o.unmatched;
            tot.at1 += o.at1;
            tot.at5 += o.at5;
            tot.at10 += o.at10;
            tot.at20 += o.at20;
        }
        println!();
    }
    print!("| **all** ({}) |", totals[0].n);
    for o in &totals {
        print!(
            " {} / **{}** / {} / {} / {}; {:.2} / {:.2} / {:.2} |",
            o.resolved_right,
            o.resolved_wrong,
            o.ambiguous_with,
            o.ambiguous_without,
            o.unmatched,
            o.at1 as f64 / o.n as f64,
            o.at5 as f64 / o.n as f64,
            o.at10 as f64 / o.n as f64
        );
    }
    println!("\n");
}

/// The shortlist alone: of the queries the given decision leaves UNMATCHED,
/// how often the right item is within the first k listed.
fn shortlist_table(
    title: &str,
    w: &World,
    modes: &[Mode],
    lexical: &Params,
    hybrid: &Params,
    by: &dyn Fn(&Query) -> String,
    half: Half,
) {
    println!("### {title}\n");
    println!("Only the guesses that come back `unmatched`: the right item within the first 5 / 10 / 20 listed.\n");
    let mut keys: Vec<String> = Vec::new();
    let mut table: Vec<BTreeMap<String, (usize, usize, usize, usize)>> =
        vec![BTreeMap::new(); modes.len()];
    for q in w.queries.iter().filter(|q| keep(q, half)) {
        let key = by(q);
        for (m, mode) in modes.iter().enumerate() {
            let (status, list) = offer(w, q, mode, lexical, hybrid);
            if status != Status::Unmatched {
                continue;
            }
            if !keys.contains(&key) {
                keys.push(key.clone());
            }
            let rank = list_rank(&list, &q.targets);
            let e = table[m].entry(key.clone()).or_default();
            e.0 += 1;
            e.1 += (rank <= 5) as usize;
            e.2 += (rank <= 10) as usize;
            e.3 += (rank <= 20) as usize;
        }
    }
    print!("| class |");
    for m in modes {
        print!(" {} |", m.name);
    }
    println!();
    print!("|---|");
    for _ in modes {
        print!("---|");
    }
    println!();
    let mut totals = vec![(0usize, 0usize, 0usize, 0usize); modes.len()];
    for k in &keys {
        print!("| {k} |");
        for (m, t) in table.iter().enumerate() {
            match t.get(k) {
                Some(e) => {
                    print!(" {} / {} / {} of {} |", e.1, e.2, e.3, e.0);
                    totals[m].0 += e.0;
                    totals[m].1 += e.1;
                    totals[m].2 += e.2;
                    totals[m].3 += e.3;
                }
                None => print!(" - |"),
            }
        }
        println!();
    }
    print!("| **all** |");
    for e in &totals {
        let f = |x: usize| if e.0 == 0 { 0.0 } else { x as f64 / e.0 as f64 };
        print!(
            " {} / {} / {} of {} ({:.2} / {:.2} / {:.2}) |",
            e.1,
            e.2,
            e.3,
            e.0,
            f(e.1),
            f(e.2),
            f(e.3)
        );
    }
    println!("\n");
}

// ---------------------------------------------------------------- tuning

/// Mean over the spike's groups of top-1 (its tuning objective).
fn objective(w: &World, params: &Params, half: Half) -> f64 {
    let mut by: BTreeMap<&'static str, (usize, usize)> = BTreeMap::new();
    for q in w.queries.iter().filter(|q| keep(q, half)) {
        let s = w.hybrid(q, params);
        let ok = if is_bare(&q.cls) {
            base::bare_eval(&s.score, &q.targets).0
        } else {
            rank_of(&s.score, &q.targets) == 1
        };
        let e = by.entry(group_of(&q.cls)).or_default();
        e.0 += 1;
        e.1 += ok as usize;
    }
    by.values().map(|(n, k)| *k as f64 / *n as f64).sum::<f64>() / by.len() as f64
}

fn tune(name: &str, w: &World) {
    println!("### Parameters: {name}\n");
    println!(
        "Objective: mean over the query groups of top-1 (the spike's). Chosen on the DEV half.\n"
    );
    println!("| alpha | lambda | beta | dev | test |\n|---:|---:|---:|---:|---:|");
    let mut best: Option<(f64, Params)> = None;
    for alpha in [0.3f32, 0.5, 0.7] {
        for lambda in [0.3f32, 0.5, 0.8] {
            for beta in [1.0f32, 2.0] {
                let p = Params {
                    alpha,
                    lambda,
                    beta,
                    ..Params::default()
                };
                let dev = objective(w, &p, Half::Dev);
                let test = objective(w, &p, Half::Test);
                println!("| {alpha} | {lambda} | {beta} | {dev:.4} | {test:.4} |");
                if best.as_ref().is_none_or(|b| dev > b.0) {
                    best = Some((dev, p));
                }
            }
        }
    }
    let (dev, p) = best.unwrap();
    let h = Params::hybrid();
    println!(
        "\nBest on dev: alpha {} lambda {} beta {} ({dev:.4}). `Params::hybrid()` (alpha {} lambda {} beta {}): dev {:.4}, test {:.4}.\n",
        p.alpha,
        p.lambda,
        p.beta,
        h.alpha,
        h.lambda,
        h.beta,
        objective(w, &h, Half::Dev),
        objective(w, &h, Half::Test)
    );
}

// ---------------------------------------------------------------- examples

fn show(w: &World, cls: &str, text: &str, hybrid: &Params) {
    let Some(q) = w.queries.iter().find(|q| q.cls == cls && q.q == text) else {
        return;
    };
    let names = ranked(w.index, &w.hybrid(q, hybrid), &|_| true);
    let notes = w.note_vector(q, CAP);
    let description =
        is_description_like(&flat_of(q), names.first().map_or(0.0, |c| c.lexical), TAU);
    let lex = ranked(w.index, &w.lexical(q, &Params::default()), &|_| true);
    println!(
        "`{}` → {}\n",
        q.q,
        q.targets
            .iter()
            .map(|t| w.index.path_string(*t))
            .collect::<Vec<_>>()
            .join(" | ")
    );
    println!(
        "- today (lexical): {}",
        lex.iter()
            .take(6)
            .map(|c| w.index.label(c.item).to_string())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let list = shortlist(
        &names,
        &notes,
        Shortlist::Routed { description },
        hybrid.alpha,
        8,
    );
    println!(
        "- with vectors: {}\n",
        list.iter()
            .map(|o| format!(
                "{} [{}]",
                w.index.label(o.candidate.item),
                o.evidence.as_str()
            ))
            .collect::<Vec<_>>()
            .join(", ")
    );
}

// ---------------------------------------------------------------- differences

/// Where deciding on blended scores resolves WRONGLY and deciding on lexical
/// scores did not: the cases to read before trusting the blend.
fn new_wrongs(w: &World, lexical: &Params, hybrid: &Params) {
    let line = |c: &Candidate| {
        format!(
            "{} (score {:.3}, leaf {:.3} = lexical {:.3} / vector {:.3}, context {:.3})",
            w.index.path_string(c.item),
            c.score,
            c.leaf,
            c.lexical,
            c.semantic,
            c.context
        )
    };
    for q in w.queries {
        let lex = ranked(w.index, &w.lexical(q, lexical), &|_| true);
        let hyb = ranked(w.index, &w.hybrid(q, hybrid), &|_| true);
        let lo = decide_ranked(&lex, lexical, CAP);
        let ho = decide_ranked(&hyb, hybrid, CAP);
        let wrong = |o: &ros_madair_resolve::Outcome| {
            o.status == Status::Resolved
                && (is_bare(&q.cls) || !q.targets.contains(&o.candidates[0].item))
        };
        if wrong(&ho) && !wrong(&lo) {
            println!(
                "- `{}`{} [{}], wanted {}",
                q.q,
                q.ctx
                    .as_ref()
                    .map(|c| format!(" under `{c}`"))
                    .unwrap_or_default(),
                q.cls,
                q.targets
                    .iter()
                    .map(|t| w.index.path_string(*t))
                    .collect::<Vec<_>>()
                    .join(" | ")
            );
            println!(
                "  - lexical: {:?}: {}",
                lo.status,
                lo.candidates
                    .iter()
                    .take(3)
                    .map(line)
                    .collect::<Vec<_>>()
                    .join("; ")
            );
            println!("  - blended: resolved to {}", line(&ho.candidates[0]));
            if let Some(t) = hyb.iter().find(|c| q.targets.contains(&c.item)) {
                println!("  - the right one, blended: {}", line(t));
            }
        }
    }
    println!();
}

// ---------------------------------------------------------------- cost

/// What the vector channel costs the matcher, model excluded: how many texts a
/// guess needs embedded, and the scoring time with and without vectors.
fn cost(name: &str, w: &World, lexical: &Params, hybrid: &Params) {
    let mut counts: Vec<usize> = w
        .queries
        .iter()
        .map(|q| query_texts(w.index, &guess_of(q)).len())
        .collect();
    counts.sort_unstable();
    let n = counts.len();
    let time = |f: &dyn Fn(&Query)| -> Vec<f64> {
        let mut ms: Vec<f64> = w
            .queries
            .iter()
            .map(|q| {
                let t = std::time::Instant::now();
                f(q);
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
        ms
    };
    let lex = time(&|q| {
        let s = w.lexical(q, lexical);
        std::hint::black_box(ranked(w.index, &s, &|_| true));
    });
    let hyb = time(&|q| {
        let s = w.hybrid(q, hybrid);
        std::hint::black_box(ranked(w.index, &s, &|_| true));
    });
    let note = time(&|q| {
        std::hint::black_box(w.note_vector(q, CAP));
    });
    let pct = |v: &[f64], p: f64| v[((v.len() - 1) as f64 * p) as usize];
    println!("### Cost of the matcher: {name}\n");
    println!(
        "{} items, {} label strings. Query vectors are given (the model's time is separate; see the header).\n",
        w.index.len(),
        w.index.strings().len()
    );
    println!("| | median | 95th percentile | max |\n|---|---:|---:|---:|");
    println!(
        "| texts to embed per guess (label channel) | {} | {} | {} |",
        counts[n / 2],
        counts[(n - 1) * 95 / 100],
        counts[n - 1]
    );
    for (label, v) in [
        ("score + rank, lexical (ms)", &lex),
        ("score + rank, with label vectors (ms)", &hyb),
        ("note-vector ranking (ms)", &note),
    ] {
        println!(
            "| {label} | {:.2} | {:.2} | {:.2} |",
            pct(v, 0.5),
            pct(v, 0.95),
            pct(v, 1.0)
        );
    }
    println!();
}

// ---------------------------------------------------------------- main

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("texts") => {
            let out = args.get(1).expect("texts <out.tsv>");
            write_texts(Path::new(out));
        }
        Some("run") => {
            let path = args.get(1).expect("run <vectors.tsv>");
            run(Path::new(path));
        }
        _ => {
            eprintln!("usage: vector_eval texts <out.tsv> | vector_eval run <vectors.tsv>");
            std::process::exit(2);
        }
    }
}

fn run(path: &Path) {
    let dir = bench_dir();
    let dump = load_dump(path);
    println!("# The vector channel on the spike's queries\n");
    println!("Generated by `crates/ros-madair-resolve/examples/vector_eval.rs` (see `bench/terms/vectors_eval.sh`).\n");
    for h in &dump.header {
        println!("- {h}");
    }
    println!(
        "- loaded: {} label vectors, {} note vectors, {} label-channel query vectors, {} note-channel query vectors, {} d\n",
        dump.label.len(),
        dump.note.len(),
        dump.q.len(),
        dump.d.len(),
        dump.dim
    );

    let lexical = Params::default();
    let hybrid = Params::hybrid();
    let by_class = |q: &Query| q.cls.clone();
    let by_group = |q: &Query| group_of(&q.cls).to_string();

    // -------- concepts
    let rows: Vec<Row> = load_concepts(&dir);
    let plain = build(&rows, false, false, LabelKind::Alternative);
    let alt = build(&rows, true, false, LabelKind::Alternative);
    let queries = concept_queries(&dir, &rows, &plain);
    let w_alt = World::new(&alt, &queries, &dump);
    let w_plain = World::new(&plain, &queries, &dump);
    let (have, of) = w_alt.vectors.label_coverage();
    let (notes, items) = w_alt.vectors.note_coverage();
    println!(
        "## Concepts: {} items, {} queries. Label strings with a vector: {have} of {of}; notes: {notes} distinct on {items} items.\n",
        rows.len(),
        queries.len()
    );

    tune("concepts, alternative labels on", &w_alt);

    ranking_table(
        "Ranking by group, alternative labels in the head, all queries",
        &w_alt,
        lexical,
        hybrid,
        &by_group,
        Half::All,
    );
    ranking_table(
        "Ranking by group, alternative labels in the head, TEST half",
        &w_alt,
        lexical,
        hybrid,
        &by_group,
        Half::Test,
    );
    ranking_table(
        "Ranking by class, alternative labels in the head, all queries",
        &w_alt,
        lexical,
        hybrid,
        &by_class,
        Half::All,
    );
    ranking_table(
        "Ranking by group, NO alternative labels in the head, all queries",
        &w_plain,
        lexical,
        hybrid,
        &by_group,
        Half::All,
    );
    ranking_table(
        "Ranking by class, NO alternative labels in the head, all queries",
        &w_plain,
        lexical,
        hybrid,
        &by_class,
        Half::All,
    );

    let today = Mode {
        name: "today: lexical, lexical list",
        hybrid_decision: false,
        list: None,
        accept_vector: None,
        agree: false,
    };
    let lex_then = |name: &'static str, how: ListHow| Mode {
        name,
        hybrid_decision: false,
        list: Some(how),
        accept_vector: None,
        agree: false,
    };
    let hyb = |name: &'static str, how: ListHow, accept_vector: Option<f32>| Mode {
        name,
        hybrid_decision: true,
        list: Some(how),
        accept_vector,
        agree: false,
    };
    let agreed = |name: &'static str, how: ListHow| Mode {
        name,
        hybrid_decision: true,
        list: Some(how),
        accept_vector: None,
        agree: true,
    };
    let decisions = [
        today,
        lex_then("lexical decision, vector shortlist", ListHow::RoutedMixed),
        hyb(
            "blended decision, vector shortlist",
            ListHow::RoutedMixed,
            None,
        ),
        agreed(
            "SHIPPED: blended decision where spelling agrees, vector shortlist",
            ListHow::RoutedMixed,
        ),
    ];
    offered_table(
        "What is offered, by class, alternative labels in the head, all queries",
        &w_alt,
        &decisions,
        &lexical,
        &hybrid,
        &by_class,
        Half::All,
    );
    offered_table(
        "What is offered, by group, alternative labels in the head, TEST half",
        &w_alt,
        &decisions,
        &lexical,
        &hybrid,
        &by_group,
        Half::Test,
    );
    offered_table(
        "What is offered, by class, NO alternative labels in the head, all queries",
        &w_plain,
        &decisions,
        &lexical,
        &hybrid,
        &by_class,
        Half::All,
    );

    let lists = [
        today,
        agreed("name ranking only", ListHow::Name),
        agreed("interleaved 1:1", ListHow::Interleave),
        agreed("routed, one channel", ListHow::Routed),
        agreed("SHIPPED: routed, 2:1 mixed", ListHow::RoutedMixed),
    ];
    shortlist_table(
        "The shortlist alone, by class, alternative labels in the head",
        &w_alt,
        &lists,
        &lexical,
        &hybrid,
        &by_class,
        Half::All,
    );
    shortlist_table(
        "The shortlist alone, by class, NO alternative labels in the head",
        &w_plain,
        &lists,
        &lexical,
        &hybrid,
        &by_class,
        Half::All,
    );
    shortlist_table(
        "The shortlist alone, by group, alternative labels in the head, TEST half",
        &w_alt,
        &lists,
        &lexical,
        &hybrid,
        &by_group,
        Half::Test,
    );

    let accepts = [
        agreed("SHIPPED (spelling must agree)", ListHow::RoutedMixed),
        hyb(
            "blended top, lexical evidence ≥ 0.6",
            ListHow::RoutedMixed,
            None,
        ),
        hyb("or blended leaf ≥ 0.8", ListHow::RoutedMixed, Some(0.8)),
        hyb("or blended leaf ≥ 0.7", ListHow::RoutedMixed, Some(0.7)),
        hyb("or blended leaf ≥ 0.6", ListHow::RoutedMixed, Some(0.6)),
        hyb("or blended leaf ≥ 0.5", ListHow::RoutedMixed, Some(0.5)),
    ];
    offered_table(
        "Letting a vector match resolve: by group, alternative labels in the head",
        &w_alt,
        &accepts,
        &lexical,
        &hybrid,
        &by_group,
        Half::All,
    );
    offered_table(
        "Letting a vector match resolve: by group, NO alternative labels in the head",
        &w_plain,
        &accepts,
        &lexical,
        &hybrid,
        &by_group,
        Half::All,
    );
    offered_table(
        "Letting a vector match resolve: the synonym and paraphrase classes, NO alternative labels",
        &w_plain,
        &accepts,
        &lexical,
        &hybrid,
        &|q: &Query| {
            if ["alt", "para", "homo-para", "gold-para", "typo"].contains(&q.cls.as_str()) {
                q.cls.clone()
            } else {
                "(other)".into()
            }
        },
        Half::All,
    );

    println!("### Examples (alternative labels in the head)\n");
    for (cls, text) in [
        (
            "para",
            "black glassy volcanic stone knapped into arrowheads",
        ),
        ("alt", "perspex"),
        ("alt", "quicksilver"),
        ("typo", "obsidain"),
    ] {
        show(&w_alt, cls, text, &hybrid);
    }
    println!("### Examples (NO alternative labels in the head)\n");
    for (cls, text) in [
        ("alt", "perspex"),
        ("alt", "quicksilver"),
        ("alt", "hessian"),
    ] {
        show(&w_plain, cls, text, &hybrid);
    }

    println!("### Resolved wrongly on the blend and not on spelling alone (alternative labels in the head)\n");
    new_wrongs(&w_alt, &lexical, &hybrid);
    cost("concepts, alternative labels on", &w_alt, &lexical, &hybrid);

    // -------- schema
    let srows = load_schema(&dir);
    let s_plain = build(&srows, false, false, LabelKind::Alias);
    let s_full = build(&srows, true, true, LabelKind::Alias);
    let squeries = schema_queries(&dir, &srows, &s_plain);
    let ws = World::new(&s_full, &squeries, &dump);
    let (have, of) = ws.vectors.label_coverage();
    let (notes, items) = ws.vectors.note_coverage();
    println!(
        "## Schema: {} elements, {} queries (aliases and ontology labels on). Label strings with a vector: {have} of {of}; descriptions: {notes} distinct on {items} elements.\n",
        srows.len(),
        squeries.len()
    );
    tune("schema, aliases and ontology labels on", &ws);
    println!("### Schema: resolved wrongly on the blend and not on spelling alone\n");
    new_wrongs(&ws, &lexical, &hybrid);
    ranking_table(
        "Schema ranking by class, all queries",
        &ws,
        lexical,
        hybrid,
        &by_class,
        Half::All,
    );
    offered_table(
        "Schema: what is offered, by class",
        &ws,
        &decisions,
        &lexical,
        &hybrid,
        &by_class,
        Half::All,
    );
    shortlist_table(
        "Schema: the shortlist alone, by class",
        &ws,
        &lists,
        &lexical,
        &hybrid,
        &by_class,
        Half::All,
    );
    offered_table(
        "Schema: letting a vector match resolve, by class",
        &ws,
        &accepts,
        &lexical,
        &hybrid,
        &by_class,
        Half::All,
    );
}
