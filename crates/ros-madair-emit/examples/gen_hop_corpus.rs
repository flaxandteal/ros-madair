// SPDX-License-Identifier: AGPL-3.0-or-later
//! **Multihop benchmark corpus generator** (Phase 0, WP0.1).
//!
//! ```text
//! cargo build --release -j2 -p ros-madair-emit --example gen_hop_corpus
//! target/release/examples/gen_hop_corpus --edges 1000000 --out DIR [--seed 42]
//! ```
//!
//! Writes the synthetic seven-model corpus of `bench/multihop/SPEC.md` under DIR:
//!
//! - `input/graphs/*.json` + `input/resources/<model>/<model>_NNNNN.json` — the
//!   alizarin data_dir layout `ros-madair-emit` reads (streamed, one chunk file per
//!   `CHUNK` resources; nothing proportional to the edge count is held in memory
//!   beyond one bit per resource for seed eligibility);
//! - `csv/` — the baseline export (`nodes_<Model>.csv`, `edges__<Src>__<pred>__<Tgt>.csv`);
//! - `seeds.json` — 20 seeds per seeded query, drawn with RNG 42 among resources that
//!   have at least one edge on the query's first hop;
//! - `params.json` — the fixed C1 bbox and the node/graph ids the harnesses need;
//! - `stats.json` — resource and edge counts per model/predicate;
//! - `GEN_DONE` — written last by the generator. `READY` (with the corpus fingerprint) is
//!   written only by `bench/multihop/make_corpus.sh`, after emit + sign + verify succeed.
//!
//! Deterministic: a self-contained splitmix64 stream per model (no RNG crate), fixed
//! generation order, hand-formatted JSON. Same `--seed` + `--edges` ⇒ byte-identical
//! output.
//!
//! Schema (one nodegroup per model, cardinality 1, every link `resource-instance-list`):
//! Building{footprint, role, keyholder→Person 0–3, insured_by→Policy 0–1}
//! Person{name, member_of→Organisation 0–2, carer→Person 0–1 (p 0.9), lives_at→Building 0–1 (p 0.95)}
//! Organisation{name, holds_keys_for→Building Zipf~5, parent→Organisation 0–1 (depth ≤ 8)}
//! Policy{name, insurer→Organisation 1, covers→Building Zipf~4}
//! Lemma{headword, sense→Sense 1–4, see_also→Lemma Zipf~2, derived_from→Lemma 0–1 (≤ 10)}
//! Sense{gloss_text, gloss→Sense 0–2, example→Example 0–3}
//! Example{text, contributor→Person 1}

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

const CHUNK: usize = 20_000;
const MAX_DEG: usize = 5_000;
const SEEDS_PER_QUERY: usize = 20;

// ---------------------------------------------------------------------------
// Deterministic RNG
// ---------------------------------------------------------------------------

struct Rng(u64);
impl Rng {
    fn new(seed: u64) -> Self {
        Rng(seed ^ 0x9E37_79B9_7F4A_7C15)
    }
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// Uniform in [0, 1).
    fn f(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
    /// Uniform integer in [lo, hi].
    fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + self.below(hi - lo + 1)
    }
    fn chance(&mut self, p: f64) -> bool {
        self.f() < p
    }
    /// Heavy-tailed (Lomax, shape 2.2) degree with the given mean, capped.
    fn zipf_deg(&mut self, mean: f64) -> usize {
        let a = 2.2;
        let lambda = mean * (a - 1.0);
        let u = 1.0 - self.f(); // (0, 1]
        let x = lambda * (u.powf(-1.0 / a) - 1.0);
        ((x + 0.5).floor() as usize).min(MAX_DEG)
    }
    /// Skewed target pick: 25% from a power-law head (hubs at low indices), else
    /// uniform.
    fn pick(&mut self, n: usize) -> usize {
        if self.chance(0.25) {
            ((n as f64) * self.f().powi(4)) as usize % n
        } else {
            self.below(n)
        }
    }
    fn gauss(&mut self) -> f64 {
        let u1 = 1.0 - self.f();
        let u2 = self.f();
        (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()
    }
}

/// `k` distinct skewed picks from `0..n` (fewer if `n` is small), in draw order.
fn distinct_picks(rng: &mut Rng, n: usize, k: usize, exclude: Option<usize>) -> Vec<usize> {
    let k = k.min(n.saturating_sub(exclude.is_some() as usize));
    let mut out: Vec<usize> = Vec::with_capacity(k);
    let mut seen = std::collections::HashSet::with_capacity(k * 2);
    let mut tries = 0;
    while out.len() < k && tries < k * 20 + 20 {
        tries += 1;
        let t = rng.pick(n);
        if Some(t) == exclude || !seen.insert(t) {
            continue;
        }
        out.push(t);
    }
    out
}

// ---------------------------------------------------------------------------
// Schema
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum M {
    Building = 0,
    Person = 1,
    Organisation = 2,
    Policy = 3,
    Lemma = 4,
    Sense = 5,
    Example = 6,
}
const MODELS: [M; 7] = [
    M::Building,
    M::Person,
    M::Organisation,
    M::Policy,
    M::Lemma,
    M::Sense,
    M::Example,
];
impl M {
    fn name(self) -> &'static str {
        match self {
            M::Building => "Building",
            M::Person => "Person",
            M::Organisation => "Organisation",
            M::Policy => "Policy",
            M::Lemma => "Lemma",
            M::Sense => "Sense",
            M::Example => "Example",
        }
    }
    fn tag(self) -> usize {
        self as usize + 1
    }
    /// Resources per "unit" (sizes scale with --edges).
    fn per_unit(self) -> usize {
        match self {
            M::Building => 40,
            M::Person => 40,
            M::Organisation => 4,
            M::Policy => 7,
            M::Lemma => 20,
            M::Sense => 40,
            M::Example => 60,
        }
    }
    fn graph_id(self) -> String {
        format!("{:02x}a00000-0000-4000-8000-000000000000", self.tag())
    }
    fn root_id(self) -> String {
        format!("{:02x}a00000-0000-4000-8000-0000000000ff", self.tag())
    }
    fn ng_id(self) -> String {
        format!("{:02x}c00000-0000-4000-8000-000000000000", self.tag())
    }
    fn node_id(self, k: usize) -> String {
        format!(
            "{:02x}b000{:02x}-0000-4000-8000-000000000000",
            self.tag(),
            k
        )
    }
    fn rid(self, i: usize) -> String {
        format!("{:02x}000000-0000-4000-8000-{:012x}", self.tag(), i)
    }
    fn tile_id(self, i: usize) -> String {
        format!("{:02x}d00000-0000-4000-8000-{:012x}", self.tag(), i)
    }
    /// (alias, datatype) of every non-root node, in node-index order.
    fn nodes(self) -> Vec<(&'static str, &'static str)> {
        let l = "resource-instance-list";
        let nodes = match self {
            M::Building => vec![
                ("footprint", "geojson-feature-collection"),
                ("role", "concept"),
                ("keyholder", l),
                ("insured_by", l),
            ],
            M::Person => vec![
                ("name", "string"),
                ("member_of", l),
                ("carer", l),
                ("lives_at", l),
            ],
            M::Organisation => vec![("name", "string"), ("holds_keys_for", l), ("parent", l)],
            M::Policy => vec![("name", "string"), ("insurer", l), ("covers", l)],
            M::Lemma => vec![
                ("headword", "string"),
                ("sense", l),
                ("see_also", l),
                ("derived_from", l),
            ],
            M::Sense => vec![("gloss_text", "string"), ("gloss", l), ("example", l)],
            M::Example => vec![("text", "string"), ("contributor", l)],
        };
        // `--dates`: appended AFTER the fixed nodes, so every existing node id is
        // unchanged and a corpus generated without the flag is byte-identical.
        let mut nodes = nodes;
        if DATES.load(std::sync::atomic::Ordering::Relaxed) {
            match self {
                M::Building => nodes.push(("built", "edtf")),
                M::Person => {
                    nodes.push(("born", "date"));
                    nodes.push(("height", "number"));
                }
                _ => {}
            }
        }
        nodes
    }
    fn node_index(self, alias: &str) -> usize {
        self.nodes().iter().position(|(a, _)| *a == alias).unwrap() + 1
    }
}

/// Set by `--dates`: Building gains `built` (edtf), Person gains `born` (date)
/// and `height` (number). Values come from their own generator, so the rest of
/// the corpus (every id, link and count) is the same with and without the flag.
static DATES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn year4(y: i64) -> String {
    format!("{}{:04}", if y < 0 { "-" } else { "" }, y.abs())
}

/// One `built` value: years -1200 to 812 (the consumer's chronology). About half
/// bare years, a fifth year-months, a fifth days, and 12% in EDTF forms that are
/// not plain `YYYY[-MM[-DD]]` (seasons, qualifiers, unspecified digits, intervals).
fn edtf_val(rng: &mut Rng) -> String {
    let y = rng.range(0, 2012) as i64 - 1200;
    let (mo, d) = (rng.range(1, 12), rng.range(1, 28));
    let r = rng.f();
    if r < 0.50 {
        year4(y)
    } else if r < 0.70 {
        format!("{}-{mo:02}", year4(y))
    } else if r < 0.88 {
        format!("{}-{mo:02}-{d:02}", year4(y))
    } else {
        match rng.below(8) {
            0 => format!("{}-21", year4(y)),
            1 => format!("{}~", year4(y)),
            2 => format!("{}?", year4(y)),
            3 => format!("{}XX", &year4(y)[..year4(y).len() - 2]),
            4 => format!("{}/{}", year4(y), year4(y + 12)),
            5 => format!("../{}", year4(y)),
            6 => format!("{}-{mo:02}~", year4(y)),
            _ => format!("{}-01/{}", year4(y), year4(y + 10)),
        }
    }
}

/// Link predicates: (src model, alias, target model).
const LINKS: [(M, &str, M); 14] = [
    (M::Building, "keyholder", M::Person),
    (M::Building, "insured_by", M::Policy),
    (M::Person, "member_of", M::Organisation),
    (M::Person, "carer", M::Person),
    (M::Person, "lives_at", M::Building),
    (M::Organisation, "holds_keys_for", M::Building),
    (M::Organisation, "parent", M::Organisation),
    (M::Policy, "insurer", M::Organisation),
    (M::Policy, "covers", M::Building),
    (M::Lemma, "sense", M::Sense),
    (M::Lemma, "see_also", M::Lemma),
    (M::Lemma, "derived_from", M::Lemma),
    (M::Sense, "gloss", M::Sense),
    (M::Sense, "example", M::Example),
];
// (Example.contributor → Person is the 15th; kept separate so LINKS stays a fixed array
// of the "first 14" — see all_links().)
fn all_links() -> Vec<(M, &'static str, M)> {
    let mut v = LINKS.to_vec();
    v.push((M::Example, "contributor", M::Person));
    v
}

const ROLES: [(&str, f64); 5] = [
    ("Shelter", 0.10),
    ("Hospital", 0.05),
    ("School", 0.15),
    ("Depot", 0.10),
    ("Housing", 0.60),
];
/// City-like geo centres (lng, lat, weight). C1's bbox is centre 0 ± 0.02°.
const CENTRES: [(f64, f64, f64); 6] = [
    (80.27, 13.08, 6.0),
    (80.20, 12.95, 3.0),
    (80.10, 13.15, 2.0),
    (79.95, 12.80, 1.5),
    (80.40, 13.30, 1.0),
    (80.05, 12.60, 0.5),
];
const C1_HALF: f64 = 0.02;

fn graph_json(m: M) -> serde_json::Value {
    use serde_json::json;
    let gid = m.graph_id();
    let root = json!({"nodeid": m.root_id(), "name": m.name(), "alias": m.name().to_lowercase(),
        "datatype": "semantic", "graph_id": gid, "istopnode": true});
    let ng = m.ng_id();
    let mut nodes = vec![
        root.clone(),
        json!({"nodeid": ng, "nodegroup_id": ng, "name": "profile", "alias": "profile",
            "datatype": "semantic", "graph_id": gid, "istopnode": false, "is_collector": true,
            "isrequired": false, "issearchable": true, "exportable": false, "sortorder": 0}),
    ];
    let mut edges = vec![
        json!({"edgeid": format!("{:02x}e00000-0000-4000-8000-000000000000", m.tag()),
        "domainnode_id": m.root_id(), "rangenode_id": ng, "graph_id": gid}),
    ];
    for (k, (alias, dt)) in m.nodes().iter().enumerate() {
        let nid = m.node_id(k + 1);
        nodes.push(
            json!({"nodeid": nid, "nodegroup_id": ng, "name": alias, "alias": alias,
            "datatype": dt, "graph_id": gid, "istopnode": false, "is_collector": false,
            "isrequired": false, "issearchable": true, "exportable": false, "sortorder": k + 1}),
        );
        edges.push(json!({"edgeid": format!("{:02x}e000{:02x}-0000-4000-8000-000000000000", m.tag(), k + 1),
            "domainnode_id": ng, "rangenode_id": nid, "graph_id": gid}));
    }
    json!({"graph": [{"graphid": gid, "name": m.name(), "root": root, "nodes": nodes,
        "nodegroups": [{"nodegroupid": ng, "cardinality": "1", "parentnodegroup_id": null}],
        "edges": edges}]})
}

// ---------------------------------------------------------------------------
// Streaming writers
// ---------------------------------------------------------------------------

struct ResWriter {
    dir: PathBuf,
    stem: String,
    chunk: usize,
    in_chunk: usize,
    out: Option<BufWriter<File>>,
}
impl ResWriter {
    fn new(root: &Path, m: M) -> std::io::Result<Self> {
        let stem = m.name().to_lowercase();
        let dir = root.join(&stem);
        fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            stem,
            chunk: 0,
            in_chunk: 0,
            out: None,
        })
    }
    fn push(&mut self, json: &str) -> std::io::Result<()> {
        if self.out.is_none() {
            let p = self
                .dir
                .join(format!("{}_{:05}.json", self.stem, self.chunk));
            let mut w = BufWriter::with_capacity(1 << 20, File::create(p)?);
            w.write_all(b"{\"business_data\":{\"resources\":[\n")?;
            self.out = Some(w);
        }
        let w = self.out.as_mut().unwrap();
        if self.in_chunk > 0 {
            w.write_all(b",\n")?;
        }
        w.write_all(json.as_bytes())?;
        self.in_chunk += 1;
        if self.in_chunk == CHUNK {
            self.close()?;
        }
        Ok(())
    }
    fn close(&mut self) -> std::io::Result<()> {
        if let Some(mut w) = self.out.take() {
            w.write_all(b"\n]}}\n")?;
            w.flush()?;
            self.chunk += 1;
            self.in_chunk = 0;
        }
        Ok(())
    }
}

struct Csvs {
    dir: PathBuf,
    edges: BTreeMap<String, BufWriter<File>>,
    counts: BTreeMap<String, u64>,
}
impl Csvs {
    fn edge(&mut self, src: M, pred: &str, tgt: M, s: &str, t: &str) -> std::io::Result<()> {
        let key = format!("edges__{}__{}__{}", src.name(), pred, tgt.name());
        if !self.edges.contains_key(&key) {
            let mut w = BufWriter::with_capacity(
                1 << 20,
                File::create(self.dir.join(format!("{key}.csv")))?,
            );
            w.write_all(b"src,tgt\n")?;
            self.edges.insert(key.clone(), w);
        }
        let w = self.edges.get_mut(&key).unwrap();
        writeln!(w, "{s},{t}")?;
        *self.counts.entry(key).or_insert(0) += 1;
        Ok(())
    }
}

/// One resource: its id, display name, and node values (alias → raw JSON value text).
fn resource_json(m: M, i: usize, name: &str, values: &[(usize, String)]) -> String {
    let rid = m.rid(i);
    let mut data = String::new();
    for (k, (node_k, v)) in values.iter().enumerate() {
        if k > 0 {
            data.push(',');
        }
        data.push_str(&format!("\"{}\":{}", m.node_id(*node_k), v));
    }
    format!(
        "{{\"resourceinstance\":{{\"resourceinstanceid\":\"{rid}\",\"graph_id\":\"{gid}\",\"name\":\"{name}\",\"legacyid\":null,\
\"descriptors\":{{\"en\":{{\"name\":\"{name}\",\"description\":\"\",\"map_popup\":\"\"}}}}}},\
\"tiles\":[{{\"tileid\":\"{tid}\",\"nodegroup_id\":\"{ng}\",\"parenttile_id\":null,\"resourceinstance_id\":\"{rid}\",\
\"sortorder\":0,\"provisionaledits\":null,\"data\":{{{data}}}}}]}}",
        gid = m.graph_id(),
        tid = m.tile_id(i),
        ng = m.ng_id(),
    )
}

fn str_val(s: &str) -> String {
    format!("{{\"en\":{{\"value\":\"{s}\",\"direction\":\"ltr\"}}}}")
}
fn links_val(tgt: M, idx: &[usize]) -> String {
    let parts: Vec<String> = idx
        .iter()
        .map(|t| format!("{{\"resourceId\":\"{}\"}}", tgt.rid(*t)))
        .collect();
    format!("[{}]", parts.join(","))
}

// ---------------------------------------------------------------------------
// Main
// ---------------------------------------------------------------------------

fn main() -> std::io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let mut edges_target: Option<u64> = None;
    let mut out: Option<PathBuf> = None;
    let mut seed: u64 = 42;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--edges" => {
                i += 1;
                edges_target = args.get(i).and_then(|v| v.replace('_', "").parse().ok());
            }
            "--out" => {
                i += 1;
                out = args.get(i).map(PathBuf::from);
            }
            "--seed" => {
                i += 1;
                seed = args.get(i).and_then(|v| v.parse().ok()).unwrap_or(42);
            }
            "--dates" => DATES.store(true, std::sync::atomic::Ordering::Relaxed),
            other => {
                eprintln!("unknown arg {other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }
    let (Some(edges_target), Some(out)) = (edges_target, out) else {
        eprintln!("usage: gen_hop_corpus --edges N --out DIR [--seed 42] [--dates]");
        std::process::exit(2);
    };

    // Expected edges per unit (see per_unit + the degree laws below): 521
    // (carer p = 0.9, lives_at p = 0.95 so Q7 — residents -> carer -> lives_at — is non-empty at the median).
    let unit = ((edges_target as f64) / 521.0).round().max(1.0) as usize;
    let n = |m: M| m.per_unit() * unit;
    eprintln!("unit={unit}; sizes: {:?}", MODELS.map(|m| (m.name(), n(m))));

    let _ = fs::remove_file(out.join("READY"));
    let _ = fs::remove_file(out.join("GEN_DONE"));
    let input = out.join("input");
    let graphs = input.join("graphs");
    let resources = input.join("resources");
    let csv = out.join("csv");
    for d in [&graphs, &resources, &csv] {
        fs::create_dir_all(d)?;
    }
    for m in MODELS {
        fs::write(
            graphs.join(format!("{}.json", m.name().to_lowercase())),
            serde_json::to_vec_pretty(&graph_json(m))?,
        )?;
    }
    let mut csvs = Csvs {
        dir: csv.clone(),
        edges: BTreeMap::new(),
        counts: BTreeMap::new(),
    };

    // Seed-eligibility bitsets (one bool per resource; the only O(N) state).
    let mut b_has_keyholder = vec![false; n(M::Building)];
    let mut b_has_insured = vec![false; n(M::Building)];
    let mut b_has_resident = vec![false; n(M::Building)];
    let mut b_has_incoming = vec![false; n(M::Building)];
    let mut o_has_parent = vec![false; n(M::Organisation)];
    let mut l_has_see_also = vec![false; n(M::Lemma)];
    let mut l_has_derived = vec![false; n(M::Lemma)];
    let mut l_has_sense = vec![false; n(M::Lemma)];
    let mut c1_shelters_in_box: u64 = 0;

    let model_rng = |m: M| Rng::new(seed.wrapping_mul(1_000_003).wrapping_add(m.tag() as u64));
    let dates = DATES.load(std::sync::atomic::Ordering::Relaxed);
    let date_rng = |m: M| Rng::new(seed.wrapping_mul(7919).wrapping_add(1000 + m.tag() as u64));

    // --- Building ---
    {
        let m = M::Building;
        let mut rng = model_rng(m);
        let mut w = ResWriter::new(&resources, m)?;
        let mut drng = date_rng(m);
        let mut nodes = BufWriter::new(File::create(csv.join("nodes_Building.csv"))?);
        writeln!(nodes, "id,name,role,lng,lat")?;
        let wsum: f64 = CENTRES.iter().map(|c| c.2).sum();
        for i in 0..n(m) {
            let mut r = rng.f() * wsum;
            let mut c = 0;
            while c + 1 < CENTRES.len() && r >= CENTRES[c].2 {
                r -= CENTRES[c].2;
                c += 1;
            }
            let lng = CENTRES[c].0 + rng.gauss() * 0.03;
            let lat = CENTRES[c].1 + rng.gauss() * 0.03;
            let (lng, lat) = ((lng * 1e6).round() / 1e6, (lat * 1e6).round() / 1e6);
            let mut r = rng.f();
            let mut role = ROLES[ROLES.len() - 1].0;
            for (name, p) in ROLES {
                if r < p {
                    role = name;
                    break;
                }
                r -= p;
            }
            if role == "Shelter"
                && (lng - CENTRES[0].0).abs() <= C1_HALF
                && (lat - CENTRES[0].1).abs() <= C1_HALF
            {
                c1_shelters_in_box += 1;
            }
            let k_kh = rng.range(0, 3);
            let kh = distinct_picks(&mut rng, n(M::Person), k_kh, None);
            let ins: Vec<usize> = if rng.chance(0.7) {
                vec![rng.pick(n(M::Policy))]
            } else {
                vec![]
            };
            let name = format!("Building {i}");
            let fc = format!(
                "{{\"type\":\"FeatureCollection\",\"features\":[{{\"type\":\"Feature\",\"properties\":{{}},\
\"geometry\":{{\"type\":\"Point\",\"coordinates\":[{lng},{lat}]}}}}]}}"
            );
            let mut vals = vec![(1, fc), (2, format!("\"{role}\""))];
            if !kh.is_empty() {
                vals.push((3, links_val(M::Person, &kh)));
                b_has_keyholder[i] = true;
            }
            if !ins.is_empty() {
                vals.push((4, links_val(M::Policy, &ins)));
                b_has_insured[i] = true;
            }
            if dates {
                vals.push((5, format!("\"{}\"", edtf_val(&mut drng))));
            }
            w.push(&resource_json(m, i, &name, &vals))?;
            writeln!(nodes, "{},{name},{role},{lng},{lat}", m.rid(i))?;
            for t in &kh {
                csvs.edge(m, "keyholder", M::Person, &m.rid(i), &M::Person.rid(*t))?;
            }
            for t in &ins {
                csvs.edge(m, "insured_by", M::Policy, &m.rid(i), &M::Policy.rid(*t))?;
            }
        }
        w.close()?;
        nodes.flush()?;
    }

    // Generic writer for the name-only models.
    fn simple_nodes(csv: &Path, m: M) -> std::io::Result<BufWriter<File>> {
        let mut w = BufWriter::new(File::create(csv.join(format!("nodes_{}.csv", m.name())))?);
        writeln!(w, "id,name")?;
        Ok(w)
    }

    // --- Person ---
    {
        let m = M::Person;
        let mut rng = model_rng(m);
        let mut w = ResWriter::new(&resources, m)?;
        let mut nodes = simple_nodes(&csv, m)?;
        let mut drng = date_rng(m);
        for i in 0..n(m) {
            let k_mo = rng.range(0, 2);
            let mo = distinct_picks(&mut rng, n(M::Organisation), k_mo, None);
            let carer: Vec<usize> = if rng.chance(0.9) {
                distinct_picks(&mut rng, n(M::Person), 1, Some(i))
            } else {
                vec![]
            };
            let lives: Vec<usize> = if rng.chance(0.95) {
                vec![rng.pick(n(M::Building))]
            } else {
                vec![]
            };
            let name = format!("Person {i}");
            let mut vals = vec![(1, str_val(&name))];
            if !mo.is_empty() {
                vals.push((2, links_val(M::Organisation, &mo)));
            }
            if !carer.is_empty() {
                vals.push((3, links_val(M::Person, &carer)));
            }
            if !lives.is_empty() {
                vals.push((4, links_val(M::Building, &lives)));
            }
            if dates {
                let (y, mo, d) = (drng.range(1900, 2010), drng.range(1, 12), drng.range(1, 28));
                vals.push((5, format!("\"{y:04}-{mo:02}-{d:02}\"")));
                vals.push((6, format!("{:.1}", 140.0 + drng.below(601) as f64 / 10.0)));
            }
            w.push(&resource_json(m, i, &name, &vals))?;
            writeln!(nodes, "{},{name}", m.rid(i))?;
            for t in &mo {
                csvs.edge(
                    m,
                    "member_of",
                    M::Organisation,
                    &m.rid(i),
                    &M::Organisation.rid(*t),
                )?;
            }
            for t in &carer {
                csvs.edge(m, "carer", M::Person, &m.rid(i), &M::Person.rid(*t))?;
            }
            for t in &lives {
                b_has_resident[*t] = true;
                b_has_incoming[*t] = true;
                csvs.edge(m, "lives_at", M::Building, &m.rid(i), &M::Building.rid(*t))?;
            }
        }
        w.close()?;
        nodes.flush()?;
    }

    // --- Organisation --- (parent forest: level = i % 8, parent one level up)
    {
        let m = M::Organisation;
        let mut rng = model_rng(m);
        let mut w = ResWriter::new(&resources, m)?;
        let mut nodes = simple_nodes(&csv, m)?;
        let levels = 8;
        let nm = n(m);
        #[allow(clippy::needless_range_loop)]
        for i in 0..nm {
            let k_hk = rng.zipf_deg(5.0);
            let hk = distinct_picks(&mut rng, n(M::Building), k_hk, None);
            let lvl = i % levels;
            let parent: Vec<usize> = if lvl > 0 && rng.chance(0.85) {
                let per_level = (nm - (lvl - 1)).div_ceil(levels);
                let p = (lvl - 1) + levels * rng.below(per_level);
                if p < nm {
                    vec![p]
                } else {
                    vec![lvl - 1]
                }
            } else {
                vec![]
            };
            let name = format!("Organisation {i}");
            let mut vals = vec![(1, str_val(&name))];
            if !hk.is_empty() {
                vals.push((2, links_val(M::Building, &hk)));
            }
            if !parent.is_empty() {
                vals.push((3, links_val(M::Organisation, &parent)));
                o_has_parent[i] = true;
            }
            w.push(&resource_json(m, i, &name, &vals))?;
            writeln!(nodes, "{},{name}", m.rid(i))?;
            for t in &hk {
                b_has_incoming[*t] = true;
                csvs.edge(
                    m,
                    "holds_keys_for",
                    M::Building,
                    &m.rid(i),
                    &M::Building.rid(*t),
                )?;
            }
            for t in &parent {
                csvs.edge(m, "parent", M::Organisation, &m.rid(i), &m.rid(*t))?;
            }
        }
        w.close()?;
        nodes.flush()?;
    }

    // --- Policy ---
    {
        let m = M::Policy;
        let mut rng = model_rng(m);
        let mut w = ResWriter::new(&resources, m)?;
        let mut nodes = simple_nodes(&csv, m)?;
        for i in 0..n(m) {
            // Few big insurers: a strongly skewed pick.
            let ins =
                vec![((n(M::Organisation) as f64) * rng.f().powi(3)) as usize % n(M::Organisation)];
            let k_cov = rng.zipf_deg(4.0);
            let cov = distinct_picks(&mut rng, n(M::Building), k_cov, None);
            let name = format!("Policy {i}");
            let mut vals = vec![(1, str_val(&name)), (2, links_val(M::Organisation, &ins))];
            if !cov.is_empty() {
                vals.push((3, links_val(M::Building, &cov)));
            }
            w.push(&resource_json(m, i, &name, &vals))?;
            writeln!(nodes, "{},{name}", m.rid(i))?;
            for t in &ins {
                csvs.edge(
                    m,
                    "insurer",
                    M::Organisation,
                    &m.rid(i),
                    &M::Organisation.rid(*t),
                )?;
            }
            for t in &cov {
                b_has_incoming[*t] = true;
                csvs.edge(m, "covers", M::Building, &m.rid(i), &M::Building.rid(*t))?;
            }
        }
        w.close()?;
        nodes.flush()?;
    }

    // --- Lemma --- (derived_from chains: level = i % 11, parent one level up)
    {
        let m = M::Lemma;
        let mut rng = model_rng(m);
        let mut w = ResWriter::new(&resources, m)?;
        let mut nodes = simple_nodes(&csv, m)?;
        let levels = 11;
        let nm = n(m);
        for i in 0..nm {
            let k_se = rng.range(1, 4);
            let se = distinct_picks(&mut rng, n(M::Sense), k_se, None);
            let k_sa = rng.zipf_deg(2.0);
            let sa = distinct_picks(&mut rng, nm, k_sa, Some(i));
            let lvl = i % levels;
            let df: Vec<usize> = if lvl > 0 && rng.chance(0.6) {
                let per_level = (nm - (lvl - 1)).div_ceil(levels);
                let p = (lvl - 1) + levels * rng.below(per_level);
                if p < nm {
                    vec![p]
                } else {
                    vec![lvl - 1]
                }
            } else {
                vec![]
            };
            let name = format!("lemma{i}");
            let mut vals = vec![(1, str_val(&name))];
            if !se.is_empty() {
                vals.push((2, links_val(M::Sense, &se)));
                l_has_sense[i] = true;
            }
            if !sa.is_empty() {
                vals.push((3, links_val(M::Lemma, &sa)));
                l_has_see_also[i] = true;
            }
            if !df.is_empty() {
                vals.push((4, links_val(M::Lemma, &df)));
                l_has_derived[i] = true;
            }
            w.push(&resource_json(m, i, &name, &vals))?;
            writeln!(nodes, "{},{name}", m.rid(i))?;
            for t in &se {
                csvs.edge(m, "sense", M::Sense, &m.rid(i), &M::Sense.rid(*t))?;
            }
            for t in &sa {
                csvs.edge(m, "see_also", M::Lemma, &m.rid(i), &m.rid(*t))?;
            }
            for t in &df {
                csvs.edge(m, "derived_from", M::Lemma, &m.rid(i), &m.rid(*t))?;
            }
        }
        w.close()?;
        nodes.flush()?;
    }

    // --- Sense ---
    {
        let m = M::Sense;
        let mut rng = model_rng(m);
        let mut w = ResWriter::new(&resources, m)?;
        let mut nodes = simple_nodes(&csv, m)?;
        for i in 0..n(m) {
            let k_gl = rng.range(0, 2);
            let gl = distinct_picks(&mut rng, n(m), k_gl, Some(i));
            let k_ex = rng.range(0, 3);
            let ex = distinct_picks(&mut rng, n(M::Example), k_ex, None);
            let name = format!("sense{i}");
            let mut vals = vec![(1, str_val(&name))];
            if !gl.is_empty() {
                vals.push((2, links_val(M::Sense, &gl)));
            }
            if !ex.is_empty() {
                vals.push((3, links_val(M::Example, &ex)));
            }
            w.push(&resource_json(m, i, &name, &vals))?;
            writeln!(nodes, "{},{name}", m.rid(i))?;
            for t in &gl {
                csvs.edge(m, "gloss", M::Sense, &m.rid(i), &m.rid(*t))?;
            }
            for t in &ex {
                csvs.edge(m, "example", M::Example, &m.rid(i), &M::Example.rid(*t))?;
            }
        }
        w.close()?;
        nodes.flush()?;
    }

    // --- Example ---
    {
        let m = M::Example;
        let mut rng = model_rng(m);
        let mut w = ResWriter::new(&resources, m)?;
        let mut nodes = simple_nodes(&csv, m)?;
        for i in 0..n(m) {
            let co = vec![rng.pick(n(M::Person))];
            let name = format!("example{i}");
            let vals = vec![(1, str_val(&name)), (2, links_val(M::Person, &co))];
            w.push(&resource_json(m, i, &name, &vals))?;
            writeln!(nodes, "{},{name}", m.rid(i))?;
            for t in &co {
                csvs.edge(m, "contributor", M::Person, &m.rid(i), &M::Person.rid(*t))?;
            }
        }
        w.close()?;
        nodes.flush()?;
    }

    for w in csvs.edges.values_mut() {
        w.flush()?;
    }

    // --- Seeds (RNG 42, independent of --seed so seed choice is a fixed rule) ---
    let mut srng = Rng::new(42);
    let mut sample = |m: M, elig: &[bool]| -> Vec<String> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let avail = elig.iter().filter(|b| **b).count();
        let want = SEEDS_PER_QUERY.min(avail);
        while out.len() < want {
            let i = srng.below(elig.len());
            if elig[i] && seen.insert(i) {
                out.push(m.rid(i));
            }
        }
        out
    };
    let mut seeds = serde_json::Map::new();
    let plan: Vec<(&str, M, &Vec<bool>)> = vec![
        ("Q1", M::Lemma, &l_has_see_also),
        ("Q2", M::Lemma, &l_has_derived),
        ("Q3", M::Lemma, &l_has_sense),
        ("Q4", M::Building, &b_has_keyholder),
        ("Q5", M::Organisation, &o_has_parent),
        ("Q6", M::Building, &b_has_insured),
        ("Q7", M::Building, &b_has_resident),
        ("C2", M::Building, &b_has_incoming),
    ];
    for (q, m, elig) in plan {
        seeds.insert(q.to_string(), serde_json::json!(sample(m, elig)));
    }
    seeds.insert("C1".into(), serde_json::json!([]));
    seeds.insert("C3".into(), serde_json::json!([]));
    let mut ordered = serde_json::Map::new();
    for k in ["Q1", "Q2", "Q3", "Q4", "Q5", "Q6", "Q7", "C1", "C2", "C3"] {
        ordered.insert(k.into(), seeds[k].clone());
    }
    fs::write(
        out.join("seeds.json"),
        serde_json::to_vec_pretty(&serde_json::Value::Object(ordered))?,
    )?;

    // --- params + stats ---
    let mut node_ids = serde_json::Map::new();
    let mut graph_ids = serde_json::Map::new();
    for m in MODELS {
        graph_ids.insert(m.name().into(), m.graph_id().into());
        let mut nm = serde_json::Map::new();
        for (alias, _) in m.nodes() {
            nm.insert(alias.into(), m.node_id(m.node_index(alias)).into());
        }
        node_ids.insert(m.name().into(), serde_json::Value::Object(nm));
    }
    let (cl, ca) = (CENTRES[0].0, CENTRES[0].1);
    let params = serde_json::json!({
        "seed": seed,
        "edges_requested": edges_target,
        "C1": {"model": "Building", "role": "Shelter",
               "bbox": {"min_lng": cl - C1_HALF, "min_lat": ca - C1_HALF,
                        "max_lng": cl + C1_HALF, "max_lat": ca + C1_HALF},
               "expected_rows": c1_shelters_in_box},
        "graph_ids": graph_ids,
        "node_ids": node_ids,
        "links": all_links().iter().map(|(s, p, t)| serde_json::json!([s.name(), p, t.name()])).collect::<Vec<_>>(),
    });
    fs::write(out.join("params.json"), serde_json::to_vec_pretty(&params)?)?;
    let total: u64 = csvs.counts.values().sum();
    let stats = serde_json::json!({
        "unit": unit,
        "resources": MODELS.iter().map(|m| (m.name().to_string(), serde_json::json!(n(*m)))).collect::<serde_json::Map<_, _>>(),
        "resources_total": MODELS.iter().map(|m| n(*m)).sum::<usize>(),
        "edges": csvs.counts,
        "edges_total": total,
    });
    fs::write(out.join("stats.json"), serde_json::to_vec_pretty(&stats)?)?;
    eprintln!("edges_total={total}");
    fs::write(out.join("GEN_DONE"), b"ok\n")?;
    Ok(())
}
