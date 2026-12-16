// SPDX-License-Identifier: AGPL-3.0-or-later
//! Re-measure the matcher on the term-resolution spike's vocabulary, schema and
//! labelled queries (`bench/terms/`), in the classes of
//! `bench/terms/results/concepts.md`.
//!
//! ```text
//! cargo run --release -p ros-madair-resolve --example resolve_eval [-- <bench/terms dir>]
//! ```
//!
//! What it prints:
//!  1. the port check: the spike's own tuned parameters, which should reproduce
//!     its "C lex-path" rows;
//!  2. the decay comparison (geometric γ against the narrowing weight) at the
//!     shipped λ and β, chosen on the DEV half and reported on both halves;
//!  3. the shipped defaults: by group and by class, the ambiguity-rule figures,
//!     the Gold cases, and how the `accept` threshold behaves.
//!
//! Its loaders and metrics are `pub` because `vector_eval.rs`, beside it,
//! includes this file as a module to measure the vector channel on the same
//! data.
//!
//! The dev/test split is the spike's (MD5 of the query, first byte even = dev).
//! Ranks are pessimistic, as there: a tie with a wrong candidate counts against.

use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};

use ros_madair_resolve::text::norm;
use ros_madair_resolve::{
    decide_ranked, describe, ranked, score, Decay, Guess, Index, IndexOptions, Item, LabelKind,
    Params, Scores, Status, TIE_EPS,
};
use serde_json::Value;

// ---------------------------------------------------------------- data

pub struct Row {
    pub id: String,
    pub label: String,
    pub qualifier: String,
    pub alt: Vec<String>,
    pub onto: Vec<String>,
    pub note: String,
    pub parent: Option<String>,
    pub synthetic: bool,
    pub source: String,
}

pub fn s(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

pub fn load_concepts(dir: &Path) -> Vec<Row> {
    let f =
        std::fs::File::open(dir.join("data/aat_materials_colors.jsonl.gz")).expect("vocabulary");
    let mut text = String::new();
    flate2::read::GzDecoder::new(f)
        .read_to_string(&mut text)
        .expect("gunzip");
    let mut rows: Vec<Row> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let v: Value = serde_json::from_str(l).expect("json line");
            Row {
                id: s(&v, "id"),
                label: s(&v, "label"),
                qualifier: s(&v, "qualifier"),
                alt: v["alt"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default(),
                onto: Vec::new(),
                note: s(&v, "note"),
                parent: v["parent"].as_str().map(String::from),
                synthetic: false,
                source: String::new(),
            }
        })
        .collect();
    // The spike's synthetic graft: plastic > by colour > {gold, silver, ivory}.
    let plastic = rows
        .iter()
        .find(|r| r.label == "plastic" && r.qualifier == "material")
        .expect("plastic (material)")
        .id
        .clone();
    let graft = |id: &str, label: &str, parent: &str| Row {
        id: format!("syn:{id}"),
        label: label.to_string(),
        qualifier: String::new(),
        alt: Vec::new(),
        onto: Vec::new(),
        note: String::new(),
        parent: Some(parent.to_string()),
        synthetic: true,
        source: String::new(),
    };
    rows.push(graft("plastic-by-colour", "by colour", &plastic));
    rows.push(graft("plastic-gold", "gold", "syn:plastic-by-colour"));
    rows.push(graft("plastic-silver", "silver", "syn:plastic-by-colour"));
    rows.push(graft("plastic-ivory", "ivory", "syn:plastic-by-colour"));
    rows
}

pub fn load_schema(dir: &Path) -> Vec<Row> {
    std::fs::read_to_string(dir.join("data/schema.jsonl"))
        .expect("schema")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let v: Value = serde_json::from_str(l).expect("json line");
            let label = s(&v, "name").trim().to_string();
            let alias = s(&v, "alias").replace('_', " ").trim().to_string();
            let alt = if !alias.is_empty() && norm(&alias) != norm(&label) {
                vec![alias]
            } else {
                Vec::new()
            };
            Row {
                id: s(&v, "id"),
                alt,
                onto: [s(&v, "cls"), s(&v, "prop")]
                    .into_iter()
                    .filter(|x| !x.is_empty())
                    .collect(),
                note: s(&v, "desc"),
                parent: v["parent"].as_str().map(String::from),
                qualifier: String::new(),
                synthetic: false,
                source: s(&v, "source"),
                label,
            }
        })
        .collect()
}

/// Build the matcher's index from rows; `alt`/`onto` switch those labels on.
/// `alt_kind` is what an alt label is (a concept's alternative label, or a
/// schema alias).
pub fn build(rows: &[Row], alt: bool, onto: bool, alt_kind: LabelKind) -> Index {
    let items = rows
        .iter()
        .map(|r| {
            let mut item = Item::new(r.id.clone()).label(LabelKind::Preferred, r.label.clone());
            if alt {
                for a in &r.alt {
                    item = item.label(alt_kind, a.clone());
                }
            }
            if onto {
                for a in &r.onto {
                    item = item.label(LabelKind::Ontology, a.clone());
                }
            }
            if let Some(p) = &r.parent {
                item = item.parent(p.clone());
            }
            item.note(r.note.clone())
        })
        .collect();
    Index::build(items, &IndexOptions::default())
}

pub struct Query {
    pub cls: String,
    pub q: String,
    pub ctx: Option<String>,
    pub targets: Vec<usize>,
    pub dev: bool,
}

pub fn load_queries(path: &Path) -> Vec<(String, String, Option<String>, Vec<String>)> {
    std::fs::read_to_string(path)
        .expect("queries")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let f: Vec<&str> = l.split('|').map(str::trim).collect();
            assert_eq!(f.len(), 4, "bad query line: {l}");
            (
                f[0].to_string(),
                f[1].to_string(),
                (!f[2].is_empty()).then(|| f[2].to_string()),
                f[3].split(';')
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(String::from)
                    .collect(),
            )
        })
        .collect()
}

pub fn is_dev(cls: &str, q: &str, ctx: &Option<String>) -> bool {
    let key = format!("{cls}|{q}|{}", ctx.as_deref().unwrap_or(""));
    md5(key.as_bytes())[0].is_multiple_of(2)
}

pub fn concept_queries(dir: &Path, rows: &[Row], index: &Index) -> Vec<Query> {
    let mut by_label: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        by_label.entry(r.label.to_lowercase()).or_default().push(i);
    }
    load_queries(&dir.join("queries/concepts.psv"))
        .into_iter()
        .map(|(cls, q, ctx, tgt)| {
            let targets =
                tgt.iter()
                    .map(|t| {
                        if t.starts_with("syn:") {
                            return index.position(t).expect("synthetic target");
                        }
                        let (label, qualifier, word) =
                            if let (Some(open), true) = (t.find('('), t.ends_with(')')) {
                                (t[..open].trim(), Some(&t[open + 1..t.len() - 1]), None)
                            } else if let Some(at) = t.find('@') {
                                (t[..at].trim(), None, Some(t[at + 1..].trim()))
                            } else {
                                (t.as_str(), None, None)
                            };
                        let mut c: Vec<usize> = by_label
                            .get(&label.to_lowercase())
                            .map(|v| v.iter().copied().filter(|&i| !rows[i].synthetic).collect())
                            .unwrap_or_default();
                        if let Some(qual) = qualifier {
                            c.retain(|&i| rows[i].qualifier == qual);
                        }
                        if let Some(word) = word {
                            c.retain(|&i| {
                                index.ancestors(i).iter().any(|a| {
                                    rows[a.item as usize].label.to_lowercase().contains(word)
                                })
                            });
                        }
                        assert_eq!(
                            c.len(),
                            1,
                            "target {t:?} of {q:?} resolves to {} rows",
                            c.len()
                        );
                        c[0]
                    })
                    .collect();
            Query {
                dev: is_dev(&cls, &q, &ctx),
                cls,
                q,
                ctx,
                targets,
            }
        })
        .collect()
}

pub fn schema_queries(dir: &Path, rows: &[Row], index: &Index) -> Vec<Query> {
    let mut paths: HashMap<String, usize> = HashMap::new();
    for (i, r) in rows.iter().enumerate() {
        paths.insert(format!("{}:{}", r.source, norm(&index.path_string(i))), i);
    }
    load_queries(&dir.join("queries/schema.psv"))
        .into_iter()
        .map(|(cls, q, ctx, tgt)| {
            let mut targets = Vec::new();
            for t in &tgt {
                if let Some(name) = t.strip_prefix("name=") {
                    let c: Vec<usize> = (0..rows.len())
                        .filter(|&i| norm(&rows[i].label) == norm(name))
                        .collect();
                    assert!(!c.is_empty(), "no node named {t:?}");
                    targets.extend(c);
                } else {
                    let (src, p) = t.split_once(':').expect("src:path");
                    let key = format!("{src}:{}", norm(p));
                    targets.push(
                        *paths
                            .get(&key)
                            .unwrap_or_else(|| panic!("schema target not found: {t:?}")),
                    );
                }
            }
            Query {
                dev: is_dev(&cls, &q, &ctx),
                cls,
                q,
                ctx,
                targets,
            }
        })
        .collect()
}

/// A spike query as a guess: a context column is `under`; a `/` path in the
/// query text is the same thing as the wire form's `>` path.
pub fn guess_of(q: &Query) -> Guess {
    match &q.ctx {
        Some(ctx) => Guess::new(q.q.clone()).under(ctx.clone()),
        None => Guess::new(text_of(&q.q)),
    }
}

pub fn text_of(q: &str) -> String {
    if q.contains('/') {
        q.replace('/', " > ")
    } else {
        q.to_string()
    }
}

// ---------------------------------------------------------------- metrics

pub fn group_of(c: &str) -> &'static str {
    if c.ends_with("bare") {
        "bare"
    } else if c.ends_with("para") || c == "s-graph" {
        "describe"
    } else if c == "s-onto" {
        "onto"
    } else if ["homo-", "gold-", "s-flat", "s-struct"]
        .iter()
        .any(|p| c.starts_with(p))
    {
        "context"
    } else {
        "name"
    }
}

pub fn is_bare(c: &str) -> bool {
    c.ends_with("bare")
}

pub fn is_ctx_homonym(c: &str) -> bool {
    (c.starts_with("homo-") || c.starts_with("gold-")) && !is_bare(c) && !c.ends_with("para")
}

/// Pessimistic rank of the best target.
pub fn rank_of(scores: &[f32], targets: &[usize]) -> usize {
    targets
        .iter()
        .map(|&t| {
            let st = scores[t];
            let above = scores.iter().filter(|&&x| x > st + TIE_EPS).count();
            let tied = scores
                .iter()
                .filter(|&&x| (x - st).abs() <= TIE_EPS)
                .count()
                - targets
                    .iter()
                    .filter(|&&u| (scores[u] - st).abs() <= TIE_EPS)
                    .count();
            1 + above + tied
        })
        .min()
        .unwrap()
}

/// Bare homonym: (the top is a sense, the senses fill the top places alone).
pub fn bare_eval(scores: &[f32], targets: &[usize]) -> (bool, bool) {
    let tmin = targets
        .iter()
        .map(|&t| scores[t])
        .fold(f32::INFINITY, f32::min);
    let tmax = targets
        .iter()
        .map(|&t| scores[t])
        .fold(f32::NEG_INFINITY, f32::max);
    let max = scores.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let top1 = tmax >= max - TIE_EPS;
    let allk = !scores
        .iter()
        .enumerate()
        .any(|(i, &x)| !targets.contains(&i) && x >= tmin - TIE_EPS);
    (top1, allk)
}

pub struct Res {
    pub rank: usize,
    pub top1: bool,
    pub top5: bool,
    /// The exact-tie set (no accept threshold), as item indices.
    pub tied: Vec<usize>,
    /// Leaf evidence of the top candidate.
    pub top_leaf: f32,
    pub top_item: Option<usize>,
}

pub fn run(index: &Index, queries: &[Query], params: &Params) -> Vec<Res> {
    run_with(index, queries, params, &guess_of)
}

pub fn run_with(
    index: &Index,
    queries: &[Query],
    params: &Params,
    guess: &dyn Fn(&Query) -> Guess,
) -> Vec<Res> {
    // The tie rule alone, as the spike measured it: no accept threshold.
    let open = Params {
        accept: 0.0,
        ..*params
    };
    queries
        .iter()
        .map(|q| {
            let sc: Scores = score(index, &guess(q), params);
            let rank = rank_of(&sc.score, &q.targets);
            let (top1, top5) = if is_bare(&q.cls) {
                bare_eval(&sc.score, &q.targets)
            } else {
                (rank == 1, rank <= 5)
            };
            let r = ranked(index, &sc, &|_| true);
            let out = decide_ranked(&r, &open, 5);
            let tied = if out.status == Status::Ambiguous {
                out.candidates.iter().map(|c| c.item).collect()
            } else {
                Vec::new()
            };
            Res {
                rank,
                top1,
                top5,
                tied,
                top_leaf: r.first().map_or(0.0, |c| c.leaf),
                top_item: r.first().map(|c| c.item),
            }
        })
        .collect()
}

pub fn mean(v: impl Iterator<Item = bool>) -> f64 {
    let v: Vec<bool> = v.collect();
    if v.is_empty() {
        return f64::NAN;
    }
    v.iter().filter(|b| **b).count() as f64 / v.len() as f64
}

#[derive(Clone, Copy, PartialEq)]
pub enum Half {
    All,
    Dev,
    Test,
}

pub fn keep(q: &Query, half: Half) -> bool {
    match half {
        Half::All => true,
        Half::Dev => q.dev,
        Half::Test => !q.dev,
    }
}

pub const GROUPS: [&str; 5] = ["name", "context", "bare", "describe", "onto"];

/// `group -> (n, top-1, top-5)`.
pub fn by_group(
    queries: &[Query],
    res: &[Res],
    half: Half,
) -> BTreeMap<&'static str, (usize, f64, f64)> {
    let mut out = BTreeMap::new();
    for g in GROUPS {
        let idx: Vec<usize> = (0..queries.len())
            .filter(|&i| group_of(&queries[i].cls) == g && keep(&queries[i], half))
            .collect();
        if idx.is_empty() {
            continue;
        }
        out.insert(
            g,
            (
                idx.len(),
                mean(idx.iter().map(|&i| res[i].top1)),
                mean(idx.iter().map(|&i| res[i].top5)),
            ),
        );
    }
    out
}

pub fn group_row(name: &str, queries: &[Query], res: &[Res], half: Half) -> String {
    let g = by_group(queries, res, half);
    let cells: Vec<String> = GROUPS
        .iter()
        .filter_map(|k| g.get(k))
        .map(|(_, a, b)| format!("{a:.2} / {b:.2}"))
        .collect();
    let m = g.values().map(|x| x.1).sum::<f64>() / g.len() as f64;
    format!("| {name} | {} | **{m:.2}** |", cells.join(" | "))
}

pub fn group_head(queries: &[Query], half: Half) -> String {
    let res: Vec<Res> = Vec::new();
    let _ = res;
    let mut cols = Vec::new();
    for g in GROUPS {
        let n = queries
            .iter()
            .filter(|q| group_of(&q.cls) == g && keep(q, half))
            .count();
        if n > 0 {
            cols.push(format!("{g} ({n})"));
        }
    }
    format!(
        "| method | {} | mean top-1 |\n|---|{}",
        cols.join(" | "),
        "---:|".repeat(cols.len() + 1)
    )
}

/// The tuning objective of the spike: mean over the groups of top-1.
pub fn objective(queries: &[Query], res: &[Res], half: Half) -> f64 {
    let g = by_group(queries, res, half);
    g.values().map(|x| x.1).sum::<f64>() / g.len() as f64
}

pub fn class_table(queries: &[Query], res: &[Res], half: Half) -> String {
    let mut classes: Vec<&str> = Vec::new();
    for q in queries {
        if !classes.contains(&q.cls.as_str()) {
            classes.push(&q.cls);
        }
    }
    let mut out = String::from("| class | n | top-1 | top-5 |\n|---|---:|---:|---:|\n");
    for c in classes {
        let idx: Vec<usize> = (0..queries.len())
            .filter(|&i| queries[i].cls == c && keep(&queries[i], half))
            .collect();
        if idx.is_empty() {
            continue;
        }
        out.push_str(&format!(
            "| {c} | {} | {:.2} | {:.2} |\n",
            idx.len(),
            mean(idx.iter().map(|&i| res[i].top1)),
            mean(idx.iter().map(|&i| res[i].top5)),
        ));
    }
    out
}

pub fn ambiguity(queries: &[Query], res: &[Res], half: Half) -> String {
    let (mut bare, mut bare_exact, mut bare_complete) = (0, 0, 0);
    let (mut ctx, mut ctx_ok) = (0, 0);
    let (mut control, mut control_flag) = (0, 0);
    let (mut para, mut para_flag) = (0, 0);
    for (q, r) in queries.iter().zip(res).filter(|(q, _)| keep(q, half)) {
        let flag = r.tied.len() > 1;
        let mut tied = r.tied.clone();
        tied.sort_unstable();
        let mut want = q.targets.clone();
        want.sort_unstable();
        if is_bare(&q.cls) {
            bare += 1;
            if flag && want.iter().all(|t| tied.contains(t)) {
                bare_complete += 1;
            }
            if flag && tied == want {
                bare_exact += 1;
            }
        } else if is_ctx_homonym(&q.cls) {
            ctx += 1;
            if r.rank == 1 && !flag {
                ctx_ok += 1;
            }
        } else if q.cls.ends_with("para") || q.cls == "s-graph" {
            para += 1;
            para_flag += usize::from(flag);
        } else {
            control += 1;
            control_flag += usize::from(flag);
        }
    }
    let pct = |a: usize, b: usize| {
        if b == 0 {
            "n/a".to_string()
        } else {
            format!("{:.2}", a as f64 / b as f64)
        }
    };
    format!(
        "bare homonyms flagged with all their senses: {bare_complete} / {bare}; with EXACTLY their senses: {bare_exact} / {bare}\n\
         homonym + context, right and not flagged: {} ({ctx_ok} / {ctx})\n\
         controls falsely flagged: {} ({control_flag} / {control})\n\
         paraphrases flagged: {} ({para_flag} / {para})",
        pct(ctx_ok, ctx),
        pct(control_flag, control),
        pct(para_flag, para),
    )
}

// ---------------------------------------------------------------- main

fn main() {
    let dir: PathBuf = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/terms"));

    let rows = load_concepts(&dir);
    let plain = build(&rows, false, false, LabelKind::Alternative);
    let alt = build(&rows, true, false, LabelKind::Alternative);
    let queries = concept_queries(&dir, &rows, &plain);
    let n_dev = queries.iter().filter(|q| q.dev).count();
    println!(
        "# concepts: {} items, {} queries ({} dev / {} test)\n",
        rows.len(),
        queries.len(),
        n_dev,
        queries.len() - n_dev
    );

    let p = |lambda: f32, decay: Decay, beta: f32| Params {
        lambda,
        decay,
        beta,
        ..Params::default()
    };

    println!("## 1. Port check: the spike's tuned parameters\n");
    println!("Spike rows (results/concepts.md, all queries, top-1 / top-5):");
    println!("  C lex-path      name 0.71 / 0.80  context 0.84 / 1.00  bare 1.00 / 1.00  describe 0.00 / 0.00");
    println!("  C lex-path+alt  name 0.89 / 0.96  context 0.85 / 1.00  bare 1.00 / 1.00  describe 0.05 / 0.12\n");
    println!("{}", group_head(&queries, Half::All));
    let spike_plain = run(&plain, &queries, &p(0.1, Decay::Geometric(0.8), 0.5));
    let spike_alt = run(&alt, &queries, &p(0.8, Decay::Geometric(1.0), 1.0));
    println!(
        "{}",
        group_row(
            "lex-path, λ=0.1 γ=0.8 β=0.5",
            &queries,
            &spike_plain,
            Half::All
        )
    );
    println!(
        "{}",
        group_row(
            "lex-path+alt, λ=0.8 γ=1.0 β=1.0",
            &queries,
            &spike_alt,
            Half::All
        )
    );
    println!("\nTest half only (spike: 0.76/0.88, 0.84/1.00, 1.00/1.00, 0.00/0.00 and 0.88/1.00, 0.84/1.00, 1.00/1.00, 0.00/0.00):\n");
    println!("{}", group_head(&queries, Half::Test));
    println!(
        "{}",
        group_row(
            "lex-path, λ=0.1 γ=0.8 β=0.5",
            &queries,
            &spike_plain,
            Half::Test
        )
    );
    println!(
        "{}",
        group_row(
            "lex-path+alt, λ=0.8 γ=1.0 β=1.0",
            &queries,
            &spike_alt,
            Half::Test
        )
    );

    println!("\n## 2. Decay: geometric against narrowing (λ = 0.3, β = 1.0, alt labels on)\n");
    println!("Objective = mean over the groups of top-1. The default is the best on DEV.\n");
    println!("| decay | dev objective | test objective | dev name / context | test name / context | all name / context |");
    println!("|---|---:|---:|---:|---:|---:|");
    let decays = [
        ("geometric γ=0.6", Decay::Geometric(0.6)),
        ("geometric γ=0.8", Decay::Geometric(0.8)),
        ("geometric γ=1.0", Decay::Geometric(1.0)),
        ("narrowing", Decay::Narrowing),
    ];
    let mut best: Option<(f64, &str, Decay)> = None;
    for (name, decay) in decays {
        let r = run(&alt, &queries, &p(0.3, decay, 1.0));
        let cell = |h: Half| {
            let g = by_group(&queries, &r, h);
            format!("{:.3} / {:.3}", g["name"].1, g["context"].1)
        };
        let dev = objective(&queries, &r, Half::Dev);
        println!(
            "| {name} | {dev:.4} | {:.4} | {} | {} | {} |",
            objective(&queries, &r, Half::Test),
            cell(Half::Dev),
            cell(Half::Test),
            cell(Half::All)
        );
        if best.is_none_or(|b| dev > b.0 + 1e-9) {
            best = Some((dev, name, decay));
        }
    }
    let (_, best_name, _) = best.unwrap();
    println!(
        "\nBest on dev: {best_name}. Shipped default: {:?}.",
        Params::default().decay
    );

    println!("\nThe same without alt labels:\n");
    println!("| decay | dev objective | test objective | all name / context |");
    println!("|---|---:|---:|---:|");
    for (name, decay) in decays {
        let r = run(&plain, &queries, &p(0.3, decay, 1.0));
        let g = by_group(&queries, &r, Half::All);
        println!(
            "| {name} | {:.4} | {:.4} | {:.3} / {:.3} |",
            objective(&queries, &r, Half::Dev),
            objective(&queries, &r, Half::Test),
            g["name"].1,
            g["context"].1
        );
    }

    println!("\nContext floor (λ = 0.3, γ = 1.0, β = 1.0, alt labels on): an ancestor less similar to the hint than the floor gives no context.\n");
    println!("| floor | dev objective | test objective | dev name / context | test name / context | dev: context right, not flagged | test: same |");
    println!("|---:|---:|---:|---:|---:|---:|---:|");
    for floor in [0.0f32, 0.2, 0.3, 0.4, 0.5, 0.6] {
        let r = run(
            &alt,
            &queries,
            &Params {
                context_floor: floor,
                ..p(0.3, Decay::Geometric(1.0), 1.0)
            },
        );
        let cell = |h: Half| {
            let g = by_group(&queries, &r, h);
            format!("{:.3} / {:.3}", g["name"].1, g["context"].1)
        };
        let ok = |h: Half| {
            let idx: Vec<usize> = (0..queries.len())
                .filter(|&i| keep(&queries[i], h) && is_ctx_homonym(&queries[i].cls))
                .collect();
            format!(
                "{:.3}",
                idx.iter()
                    .filter(|&&i| r[i].rank == 1 && r[i].tied.len() <= 1)
                    .count() as f64
                    / idx.len() as f64
            )
        };
        println!(
            "| {floor} | {:.4} | {:.4} | {} | {} | {} | {} |",
            objective(&queries, &r, Half::Dev),
            objective(&queries, &r, Half::Test),
            cell(Half::Dev),
            cell(Half::Test),
            ok(Half::Dev),
            ok(Half::Test)
        );
    }

    println!("\nλ sensitivity (shipped decay and β, alt labels on, all queries; context / name top-1):\n");
    println!("| λ | context | name |");
    println!("|---:|---:|---:|");
    for lambda in [0.0f32, 0.05, 0.1, 0.2, 0.3, 0.5, 0.8, 1.2] {
        let r = run(
            &alt,
            &queries,
            &Params {
                lambda,
                ..Params::default()
            },
        );
        let g = by_group(&queries, &r, Half::All);
        println!("| {lambda} | {:.2} | {:.2} |", g["context"].1, g["name"].1);
    }

    let d = Params::default();
    let def_plain = run(&plain, &queries, &d);
    let def_alt = run(&alt, &queries, &d);
    println!(
        "\n## 3. Shipped defaults: λ = {}, decay = {:?}, β = {}, accept = {}\n",
        d.lambda, d.decay, d.beta, d.accept
    );
    for (title, half) in [
        ("All queries", Half::All),
        ("Dev half", Half::Dev),
        ("Test half", Half::Test),
    ] {
        println!("{title}:\n");
        println!("{}", group_head(&queries, half));
        println!(
            "{}",
            group_row("lexical + hierarchy", &queries, &def_plain, half)
        );
        println!(
            "{}",
            group_row("lexical + hierarchy + alt", &queries, &def_alt, half)
        );
        println!();
    }
    println!(
        "By class, alt labels on, all queries:\n\n{}",
        class_table(&queries, &def_alt, Half::All)
    );
    println!(
        "By class, no alt labels, all queries:\n\n{}",
        class_table(&queries, &def_plain, Half::All)
    );

    println!("### Ambiguity rule (exact tie), alt labels on\n");
    println!("Spike, C lex-path+alt: 26 / 26 exactly; context right and not flagged 0.85; controls 0.07; paraphrases 0.05.\n");
    println!(
        "all queries:\n{}\n",
        ambiguity(&queries, &def_alt, Half::All)
    );
    println!(
        "test half:\n{}\n",
        ambiguity(&queries, &def_alt, Half::Test)
    );
    println!(
        "no alt labels, all queries:\n{}\n",
        ambiguity(&queries, &def_plain, Half::All)
    );
    println!(
        "spike's tuned parameters (+alt), all queries:\n{}\n",
        ambiguity(&queries, &spike_alt, Half::All)
    );

    println!("### The Gold cases (rank of the right concept; alt labels on)\n");
    println!("Spike column \"C lex + hier.\": 1 2 1 1 1 | 1 1 2 1 1 | 1 1 1 1 2 | bare: all 3.\n");
    println!("| query | spike's parameters | shipped defaults |");
    println!("|---|---:|---:|");
    for (i, q) in queries
        .iter()
        .enumerate()
        .filter(|(_, q)| q.cls.starts_with("gold-") && !q.cls.ends_with("para"))
    {
        let show = |r: &Res| {
            if is_bare(&q.cls) {
                if r.top5 {
                    format!("all {} tied", q.targets.len())
                } else if r.top1 {
                    "top is a sense".into()
                } else {
                    "miss".into()
                }
            } else {
                r.rank.to_string()
            }
        };
        let text = match &q.ctx {
            Some(c) => format!("`{}` + `{c}`", q.q),
            None => format!("`{}`", q.q),
        };
        println!(
            "| {text} | {} | {} |",
            show(&spike_alt[i]),
            show(&def_alt[i])
        );
    }

    println!("\n### The accept threshold (alt labels on, non-bare, non-paraphrase queries)\n");
    println!("A slot is `unmatched` when the top candidate's leaf evidence is below `accept`.");
    println!("Per threshold: how many slots would be accepted, and how many of those have the right concept on top or in an exact tie.\n");
    println!("| accept | dev: accepted | dev: right among accepted | test: accepted | test: right among accepted | dev paraphrases accepted | test paraphrases accepted |");
    println!("|---:|---:|---:|---:|---:|---:|---:|");
    for accept in [0.0f32, 0.3, 0.4, 0.5, 0.55, 0.6, 0.65, 0.7, 0.8] {
        let cell = |half: Half| {
            let idx: Vec<usize> = (0..queries.len())
                .filter(|&i| {
                    keep(&queries[i], half)
                        && !is_bare(&queries[i].cls)
                        && group_of(&queries[i].cls) != "describe"
                })
                .collect();
            let acc: Vec<usize> = idx
                .iter()
                .copied()
                .filter(|&i| def_alt[i].top_leaf >= accept)
                .collect();
            let right = acc
                .iter()
                .filter(|&&i| {
                    def_alt[i]
                        .top_item
                        .is_some_and(|t| queries[i].targets.contains(&t))
                        || def_alt[i]
                            .tied
                            .iter()
                            .any(|t| queries[i].targets.contains(t))
                })
                .count();
            (
                format!("{} / {}", acc.len(), idx.len()),
                format!("{:.2}", right as f64 / acc.len().max(1) as f64),
            )
        };
        let (da, dr) = cell(Half::Dev);
        let (ta, tr) = cell(Half::Test);
        let para = |half: Half| {
            let paras: Vec<usize> = (0..queries.len())
                .filter(|&i| group_of(&queries[i].cls) == "describe" && keep(&queries[i], half))
                .collect();
            format!(
                "{} / {}",
                paras
                    .iter()
                    .filter(|&&i| def_alt[i].top_leaf >= accept)
                    .count(),
                paras.len()
            )
        };
        println!(
            "| {accept} | {da} | {dr} | {ta} | {tr} | {} | {} |",
            para(Half::Dev),
            para(Half::Test)
        );
    }

    // ------------------------------------------------------------ caller-side alternates
    let alternates: HashMap<String, Vec<String>> =
        std::fs::read_to_string(dir.join("queries/synonym_alternates.psv"))
            .expect("synonym_alternates.psv")
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| {
                let (q, a) = l.split_once('|').expect("query | alternates");
                (
                    q.trim().to_string(),
                    a.split(';')
                        .map(str::trim)
                        .filter(|x| !x.is_empty())
                        .map(String::from)
                        .collect(),
                )
            })
            .collect();
    let syn: Vec<Query> = queries
        .iter()
        .filter(|q| q.cls == "alt")
        .map(|q| Query {
            cls: q.cls.clone(),
            q: q.q.clone(),
            ctx: q.ctx.clone(),
            targets: q.targets.clone(),
            dev: q.dev,
        })
        .collect();
    let with_alternates = |q: &Query| {
        let mut g = Guess::new(q.q.clone());
        for a in alternates.get(&q.q).into_iter().flatten() {
            g = g.or(a.clone());
        }
        g
    };
    println!("\n### Synonyms without stored synonyms: caller-side alternates ({} queries, class `alt`)\n", syn.len());
    println!("The querier gives its own other names for the one thing it means (`queries/synonym_alternates.psv`;");
    println!("read that file's header for how they were written and what leaked). Each alternative is scored");
    println!("separately and a candidate keeps its best.\n");
    println!("| labels in the head | guess | top-1 | top-5 | resolved outright and right | resolved outright and wrong | ambiguous | unmatched |");
    println!("|---|---|---:|---:|---:|---:|---:|---:|");
    for (labels, index) in [
        ("preferred only", &plain),
        ("preferred + alternative", &alt),
    ] {
        for (how, guess) in [
            ("as written", &guess_of as &dyn Fn(&Query) -> Guess),
            ("with caller alternates", &with_alternates),
        ] {
            let r = run_with(index, &syn, &d, guess);
            let (mut ok, mut wrong, mut amb, mut un) = (0, 0, 0, 0);
            for q in &syn {
                let out = ros_madair_resolve::resolve(index, &guess(q), &d, &|_| true, 20);
                match out.status {
                    Status::Resolved if q.targets.contains(&out.candidates[0].item) => ok += 1,
                    Status::Resolved => wrong += 1,
                    Status::Ambiguous => amb += 1,
                    Status::Unmatched => un += 1,
                }
            }
            println!(
                "| {labels} | {how} | {:.2} ({}) | {:.2} ({}) | {ok} | {wrong} | {amb} | {un} |",
                mean(r.iter().map(|x| x.top1)),
                r.iter().filter(|x| x.top1).count(),
                mean(r.iter().map(|x| x.top5)),
                r.iter().filter(|x| x.top5).count(),
            );
        }
    }
    println!("\nPer query, preferred labels only, with caller alternates (rank of the target; what came top):\n");
    println!("| query | alternates | rank | top candidate |");
    println!("|---|---|---:|---|");
    let r = run_with(&plain, &syn, &d, &with_alternates);
    for (q, x) in syn.iter().zip(&r) {
        println!(
            "| {} | {} | {} | {} |",
            q.q,
            alternates
                .get(&q.q)
                .map(|a| a.join("; "))
                .unwrap_or_default(),
            x.rank,
            x.top_item.map(|i| plain.path_string(i)).unwrap_or_default()
        );
    }

    // The description channel, called directly (the caller flags a description).
    let para: Vec<&Query> = queries
        .iter()
        .filter(|q| group_of(&q.cls) == "describe")
        .collect();
    let (mut t1, mut t5) = (0, 0);
    for q in &para {
        let c = describe(&alt, &q.q, &|_| true, 5).expect("notes");
        if c.first().is_some_and(|c| q.targets.contains(&c.item)) {
            t1 += 1;
        }
        if c.iter().any(|c| q.targets.contains(&c.item)) {
            t5 += 1;
        }
    }
    println!(
        "\n### Description channel (BM25 over scope notes) on the {} paraphrases\n\ntop-1 {:.2}, top-5 {:.2} (not pessimistic about ties; spike's BM25: 0.31 / 0.57)\n",
        para.len(),
        t1 as f64 / para.len() as f64,
        t5 as f64 / para.len() as f64
    );

    // ------------------------------------------------------------ schema
    let srows = load_schema(&dir);
    let s_plain = build(&srows, false, false, LabelKind::Alias);
    let s_full = build(&srows, true, true, LabelKind::Alias);
    let squeries = schema_queries(&dir, &srows, &s_plain);
    let s_dev = squeries.iter().filter(|q| q.dev).count();
    println!(
        "# schema: {} items, {} queries ({} dev / {} test)\n",
        srows.len(),
        squeries.len(),
        s_dev,
        squeries.len() - s_dev
    );
    println!("Spike rows (results/schema.md, all queries):");
    println!("  C lex-path           name 1.00 / 1.00  context 0.81 / 0.97  bare 1.00 / 0.70  describe 0.02 / 0.06  onto 0.35 / 0.60");
    println!("  C lex-path+alt+onto  name 1.00 / 1.00  context 0.81 / 0.97  bare 1.00 / 0.70  describe 0.07 / 0.11  onto 0.75 / 0.90\n");
    println!("{}", group_head(&squeries, Half::All));
    let r = run(&s_plain, &squeries, &p(0.8, Decay::Geometric(0.8), 1.0));
    println!(
        "{}",
        group_row("spike's parameters (λ=0.8 γ=0.8)", &squeries, &r, Half::All)
    );
    let r = run(&s_full, &squeries, &p(0.5, Decay::Geometric(1.0), 1.0));
    println!(
        "{}",
        group_row(
            "spike's parameters +alias+onto (λ=0.5 γ=1.0)",
            &squeries,
            &r,
            Half::All
        )
    );
    let r = run(&s_plain, &squeries, &d);
    println!(
        "{}",
        group_row("shipped defaults", &squeries, &r, Half::All)
    );
    let sd = run(&s_full, &squeries, &d);
    println!(
        "{}",
        group_row("shipped defaults +alias+onto", &squeries, &sd, Half::All)
    );
    let r = run(
        &s_full,
        &squeries,
        &Params {
            decay: Decay::Narrowing,
            ..d
        },
    );
    println!(
        "{}",
        group_row(
            "defaults but narrowing decay, +alias+onto",
            &squeries,
            &r,
            Half::All
        )
    );
    println!("\nTest half:\n\n{}", group_head(&squeries, Half::Test));
    println!(
        "{}",
        group_row("shipped defaults +alias+onto", &squeries, &sd, Half::Test)
    );
    println!(
        "\nAmbiguity, shipped defaults +alias+onto, all queries:\n{}",
        ambiguity(&squeries, &sd, Half::All)
    );
}

// ---------------------------------------------------------------- md5 (for the spike's split only)

pub fn md5(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32)
        .collect();
    let (mut a0, mut b0, mut c0, mut d0) =
        (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    let mut msg = input.to_vec();
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&((input.len() as u64) * 8).to_le_bytes());
    for chunk in msg.chunks(64) {
        let m: Vec<u32> = chunk
            .chunks(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    for (i, v) in [a0, b0, c0, d0].iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}
