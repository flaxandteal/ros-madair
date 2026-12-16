// SPDX-License-Identifier: AGPL-3.0-or-later
//! A memory layer and the tier: what its FILES hold, the cut that makes a
//! copy a tiered reader can be handed, the guard at open, and the write side.
//! See `docs/design/memory-layer-tier.md`.
//!
//! Every claim of absence here is made by reading the files (each Parquet file
//! row by row with every column as text, every other file as bytes), never by
//! asking a reader what it shows. The `AUDIT|` lines on stderr are the table of
//! the design note.
//!
//! The world is `support/structured_world.rs` with ONE change: the NPC field
//! `home` may point at a Place OR an NPC, so that under a tier that withholds
//! Place it is a link field the tier keeps whose target's model has to be
//! looked up (the fixture's own `home` is closed by such a tier).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ros_madair_duck::{DuckReader, TrustPolicy};
use ros_madair_emit::TierFilter;
use ros_madair_mcp::session::{Config, Session};
use ros_madair_mcp::tools::{call, call_mut};
use serde_json::{json, Value};

#[path = "support/fixture.rs"]
mod fixture;
#[path = "support/structured_world.rs"]
mod world;
use world::*;

const N: &str = G_NPC;
const P: &str = G_PLACE;

fn seen(test: &str, what: &str, saw: impl std::fmt::Display) {
    eprintln!("AUDIT|{test}|{what}|{saw}");
}

/// The world's input directory (graphs with the open `home`, records, the
/// vocabulary), written once: `(data dir, graphs dir)`.
fn input() -> &'static (PathBuf, PathBuf) {
    static INPUT: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    INPUT.get_or_init(|| {
        let dir = fixture::scratch("mlt-in");
        std::fs::create_dir_all(dir.join("graphs")).unwrap();
        for (g, mut v) in graphs() {
            for node in v["graph"][0]["nodes"].as_array_mut().unwrap() {
                if node["alias"] == "home" {
                    node["config"] = json!({"graphs": [{"graphid": G_PLACE}, {"graphid": G_NPC}]});
                }
            }
            std::fs::write(
                dir.join("graphs").join(format!("{g}.json")),
                serde_json::to_vec(&v).unwrap(),
            )
            .unwrap();
        }
        for (slug, rs) in resources() {
            let rdir = dir.join("resources").join(slug);
            std::fs::create_dir_all(&rdir).unwrap();
            std::fs::write(
                rdir.join("r.json"),
                serde_json::to_vec(&json!({"business_data": {"resources": rs}})).unwrap(),
            )
            .unwrap();
        }
        std::fs::create_dir_all(dir.join("vocabularies")).unwrap();
        std::fs::write(
            dir.join("vocabularies").join("vocab.json"),
            serde_json::to_vec(&skos()).unwrap(),
        )
        .unwrap();
        let graphs = dir.join("graphs");
        (dir, graphs)
    })
}

/// A published head of the world: text over every string, the title cache,
/// `status` promoted as a render field (as `world::head`), under `tier`.
fn publish(tag: &str, tier: Option<&TierFilter>) -> PathBuf {
    let (dir, _) = input();
    let out = fixture::scratch(&format!("mlt-{tag}"));
    let _g = fixture::ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("ROS_MADAIR_EMIT_TEXT_FIELDS", "*");
    std::env::remove_var("ROS_MADAIR_EMIT_TEXT_INDEX");
    std::env::remove_var("ROS_MADAIR_EMIT_RENDER_CACHE");
    std::env::set_var("ROS_MADAIR_RENDER_FIELDS", "status");
    let result = ros_madair_emit::emit_parquet_with_progress(
        dir.to_str().unwrap(),
        out.to_str().unwrap(),
        "https://example.org/",
        &ros_madair_handlers::default_registry(),
        &HashMap::new(),
        tier,
        None,
        None,
        &mut |_| std::ops::ControlFlow::Continue(()),
    );
    std::env::remove_var("ROS_MADAIR_EMIT_TEXT_FIELDS");
    std::env::remove_var("ROS_MADAIR_RENDER_FIELDS");
    result.unwrap_or_else(|e| panic!("emit {tag}: {e}"));
    out
}

fn base() -> &'static PathBuf {
    static BASE: OnceLock<PathBuf> = OnceLock::new();
    BASE.get_or_init(|| publish("base", None))
}

fn tier(models: &[&str], groups: &[String]) -> TierFilter {
    TierFilter {
        name: "field-tier".into(),
        exclude_models: models.iter().map(|m| m.to_string()).collect(),
        exclude_nodegroups: groups.iter().cloned().collect(),
        ..Default::default()
    }
}

/// The tiered heads the tests read over, each emitted once.
fn tiered(which: &str) -> &'static PathBuf {
    static HEADS: OnceLock<HashMap<&'static str, PathBuf>> = OnceLock::new();
    &HEADS.get_or_init(|| {
        HashMap::from([
            (
                "groups",
                publish(
                    "t-groups",
                    Some(&tier(&[], &[group(P, STATUS), group(P, GEOMETRY)])),
                ),
            ),
            (
                "status",
                publish("t-status", Some(&tier(&[], &[group(P, STATUS)]))),
            ),
            ("npc", publish("t-npc", Some(&tier(&[N], &[])))),
            ("place", publish("t-place", Some(&tier(&[P], &[])))),
        ])
    })[which]
}

fn session_under(layers: &[&Path], policy: TrustPolicy) -> Result<Session, String> {
    Session::open(&Config {
        layers: layers.iter().map(|p| p.to_path_buf()).collect(),
        graphs: vec![input().1.clone()],
        policy,
        languages: vec![],
        expansion: Default::default(),
    })
}

fn session(layers: &[&Path]) -> Session {
    session_under(layers, TrustPolicy::permissive()).expect("session")
}

fn remember(s: &mut Session, args: Value) -> Value {
    call_mut(s, "remember", args.clone()).unwrap_or_else(|e| panic!("remember {args}: {e}"))
}

/// A policy that differs from the permissive one only in refusing a
/// remembered layer that does not declare the stack's tier (the fixtures are
/// unsigned, so `strict` would refuse them for that first).
fn refusing() -> TrustPolicy {
    TrustPolicy {
        allow_untiered_memory: false,
        ..TrustPolicy::permissive()
    }
}

// ---------------------------------------------------------------- the files

/// Every file under `dir`, by its path from `dir`, as text: a Parquet file
/// as one line per row with every column cast to text (so a number reads as
/// it prints), anything else as its bytes. The lock file is left out.
fn files_of(dir: &Path) -> BTreeMap<String, String> {
    fn walk(
        root: &Path,
        dir: &Path,
        conn: &duckdb::Connection,
        out: &mut BTreeMap<String, String>,
    ) {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entries.sort();
        for path in entries {
            let name = path.strip_prefix(root).unwrap().display().to_string();
            if path.is_dir() {
                walk(root, &path, conn, out);
            } else if path.extension().is_some_and(|x| x == "parquet") {
                let lit = path.display().to_string().replace('\'', "''");
                let mut stmt = conn
                    .prepare(&format!(
                        "SELECT CAST(COLUMNS(*) AS VARCHAR) FROM read_parquet('{lit}')"
                    ))
                    .unwrap_or_else(|e| panic!("{name}: {e}"));
                let mut rows = stmt.query([]).unwrap_or_else(|e| panic!("{name}: {e}"));
                let mut text = String::new();
                while let Some(row) = rows.next().unwrap() {
                    let mut i = 0;
                    while let Ok(v) = row.get::<_, Option<String>>(i) {
                        text.push_str(v.as_deref().unwrap_or("NULL"));
                        text.push('\t');
                        i += 1;
                    }
                    text.push('\n');
                }
                out.insert(name, text);
            } else if name != "lock" {
                out.insert(
                    name,
                    String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned(),
                );
            }
        }
    }
    let conn = duckdb::Connection::open_in_memory().unwrap();
    let mut out = BTreeMap::new();
    walk(dir, dir, &conn, &mut out);
    out
}

/// The files of `files` that hold `needle`.
fn holding<'a>(files: &'a BTreeMap<String, String>, needle: &str) -> Vec<&'a str> {
    files
        .iter()
        .filter(|(_, text)| text.contains(needle))
        .map(|(name, _)| name.as_str())
        .collect()
}

/// A file's name with what varies from run to run taken out (`gen-3/x` →
/// `gen-N/x`), for the audit lines.
fn store(name: &str) -> String {
    let mut out = String::new();
    for (i, part) in name.split('/').enumerate() {
        if i > 0 {
            out.push('/');
        }
        match part.strip_prefix("gen-") {
            Some(n) if n.chars().all(|c| c.is_ascii_digit()) => out.push_str("gen-N"),
            _ => out.push_str(part),
        }
    }
    out
}

/// Assert that no file under `dir` holds any of `needles` (`(what it is,
/// the string)`). The head's own declaration of its tier is not a withheld
/// value: `manifest.json` is checked with its `tier` block taken out.
fn holds_none(label: &str, dir: &Path, needles: &[(&str, String)]) {
    let mut files = files_of(dir);
    for (_, text) in files
        .iter_mut()
        .filter(|(name, _)| name.ends_with("manifest.json"))
    {
        let mut m: Value = serde_json::from_str(text).unwrap();
        m.as_object_mut().unwrap().remove("tier");
        *text = m.to_string();
    }
    for (what, needle) in needles {
        let found = holding(&files, needle);
        assert!(
            found.is_empty(),
            "{label}: {what} ({needle:?}) is in {found:?}"
        );
    }
}

fn manifest(dir: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap()
}

// ------------------------------------------------------- the layer under test

struct Written {
    session: Session,
    dir: PathBuf,
    /// The Place and the NPC the layer made.
    chapel: String,
    wren: String,
}

impl Written {
    fn layer(&self) -> PathBuf {
        self.session
            .memory
            .as_ref()
            .unwrap()
            .layer()
            .expect("a layer")
    }
}

/// Bo's memory, written over the FULL base with the real tool. It touches a
/// base Place with a fact that has nothing to do with status or geometry
/// (Hollowmere: the layer restates its row), writes a status and a geometry
/// itself, makes a Place and an NPC, writes on a base NPC, links an NPC to a
/// Place and to an NPC in one value, and replaces a status (history).
fn bo(tag: &str) -> Written {
    let mut s = session(&[base()]);
    let dir = fixture::scratch(&format!("mlt-{tag}")).join("memory");
    s.attach_memory_named(&dir, None, Some("Bo"))
        .expect("attach");
    remember(
        &mut s,
        json!({"facts": [{"about": place(1), "set": {"tags": "Haunted"}, "note": "Ysolde said so"}]}),
    );
    remember(
        &mut s,
        json!({"facts": [{"about": place(3), "set": {"status": "Gutted by lightning"}, "note": "an older rumour"}]}),
    );
    remember(
        &mut s,
        json!({"facts": [{"about": place(3), "set": {"status": "Razed by fire"}, "replace": true, "note": "saw the smoke", "because": "the lightning tale was wrong"}]}),
    );
    remember(
        &mut s,
        json!({"facts": [{"about": place(3), "set": {"geometry": {"type": "Point", "coordinates": [13.37, 53.21]}}}]}),
    );
    let v = remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "place", "name": "The Drowned Chapel"}},
        "set": {"kind": "Ruin", "status": "Sunken deep", "geometry": {"type": "Point", "coordinates": [14.44, 54.32]}}, "note": "under the mere"}]}),
    );
    let chapel = v["remembered"][0]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{v}"))
        .to_string();
    let v = remember(
        &mut s,
        json!({"facts": [{"about": {"new": {"model": "npc", "name": "Wren Halloway"}}, "set": {"standing": "Shunned"}, "note": "nobody speaks to Wren"}]}),
    );
    let wren = v["remembered"][0]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{v}"))
        .to_string();
    remember(
        &mut s,
        json!({"facts": [{"about": npc(2), "set": {"standing": "Trusted"}, "note": "Marta vouched"}]}),
    );
    remember(
        &mut s,
        json!({"facts": [{"about": npc(4), "set": {"home": [place(3), npc(1)]}, "note": "they share the tower"}]}),
    );
    remember(
        &mut s,
        json!({"facts": [{"about": npc(3), "set": {"home": [chapel.clone()]}, "note": "sleeps in the chapel"}]}),
    );
    Written {
        session: s,
        dir,
        chapel,
        wren,
    }
}

/// What a tier that withholds the status and geometry field groups of Place
/// withholds of this world and of Bo's layer.
fn group_needles() -> Vec<(&'static str, String)> {
    vec![
        (
            "the base's status of Hollowmere (a render field)",
            "Burned".into(),
        ),
        (
            "the base's pin of Hollowmere (from its geometry)",
            "10.1,50.05".into(),
        ),
        ("a status the owner wrote", "Razed by fire".into()),
        (
            "a word of that status, as the text index holds it",
            "razed".into(),
        ),
        (
            "a word of the status of a record the owner made, in the text index",
            "sunken".into(),
        ),
        (
            "a status the owner wrote and replaced",
            "Gutted by lightning".into(),
        ),
        ("the note of a withheld fact", "saw the smoke".into()),
        (
            "the note of a retracted withheld fact",
            "an older rumour".into(),
        ),
        (
            "the reason a withheld fact replaced another",
            "the lightning tale was wrong".into(),
        ),
        ("a longitude the owner wrote", "13.37".into()),
        ("a latitude the owner wrote", "53.21".into()),
        ("a status of a record the owner made", "Sunken deep".into()),
        ("a longitude of a record the owner made", "14.44".into()),
        ("a latitude of a record the owner made", "54.32".into()),
        ("the status field group's id", group(P, STATUS)),
        ("the geometry field group's id", group(P, GEOMETRY)),
    ]
}

/// What a tier that withholds the NPC model withholds.
fn npc_needles(w: &Written) -> Vec<(&'static str, String)> {
    vec![
        ("the name of an NPC the owner made", "Wren Halloway".into()),
        ("the id of an NPC the owner made", w.wren.clone()),
        (
            "a word of that name, as the text index holds it",
            "halloway".into(),
        ),
        (
            "the note of a fact about that NPC",
            "nobody speaks to Wren".into(),
        ),
        ("the id of a base NPC (Marta)", npc(2)),
        ("the name of a base NPC, restated", "Marta".into()),
        (
            "the note of a fact about a base NPC",
            "Marta vouched".into(),
        ),
        ("the id of a base NPC (Ysolde)", npc(4)),
        ("the id of a base NPC (Hroth)", npc(3)),
        (
            "the note of a link fact of an NPC",
            "they share the tower".into(),
        ),
        (
            "the id of a base NPC named as a link target (Alder)",
            npc(1),
        ),
        ("the withheld model's id", N.into()),
        ("a field group of the withheld model", group(N, STANDING)),
        ("a field group of the withheld model", group(N, HOME)),
    ]
}

/// What a tier that withholds the Place model withholds.
fn place_needles(w: &Written) -> Vec<(&'static str, String)> {
    vec![
        (
            "the name of a Place the owner made",
            "The Drowned Chapel".into(),
        ),
        ("the id of a Place the owner made", w.chapel.clone()),
        (
            "a word of that name, as the text index holds it",
            "drowned".into(),
        ),
        (
            "the id of a base Place named as a link target (Cael Tower)",
            place(3),
        ),
        ("the id of a base Place (Hollowmere)", place(1)),
        ("the name of a base Place, restated", "Hollowmere".into()),
        (
            "the note of a fact a link to a Place was cut from",
            "they share the tower".into(),
        ),
        (
            "the note of a fact whose only link was to a Place",
            "sleeps in the chapel".into(),
        ),
        ("the note of a fact about a Place", "Ysolde said so".into()),
        ("the withheld model's id", P.into()),
        ("a field group of the withheld model", group(P, TAGS)),
    ]
}

// ------------------------------------------------------------------- 1. audit

/// THE AUDIT. A memory layer written over the full base: which file of its
/// directory holds which kind of withheld thing. This is the fault: none of
/// it may be handed to a tiered reader. The table of the design note is the
/// `AUDIT|uncut|…` lines this prints.
#[test]
fn a1_what_a_layer_written_over_the_full_base_holds_file_by_file() {
    let w = bo("a1");
    let files = files_of(&w.dir);
    seen(
        "uncut",
        "the directory",
        files.keys().map(|f| store(f)).collect::<Vec<_>>().join(" "),
    );
    let mut by_store: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    let mut check = |tier: &str, needles: &[(&'static str, String)]| {
        for (what, needle) in needles {
            let found = holding(&files, needle);
            seen(
                "uncut",
                &format!("{tier}: {what}"),
                found.iter().map(|f| store(f)).collect::<Vec<_>>().join(" "),
            );
            for f in found {
                by_store.entry(store(f)).or_default().push(what);
            }
        }
    };
    check("status+geometry withheld", &group_needles());
    check("NPC withheld", &npc_needles(&w));
    check("Place withheld", &place_needles(&w));
    for (file, whats) in &by_store {
        seen("uncut-by-file", file, whats.len());
    }
    // The pinned fault and its relatives, by store. Entry rows: the base's
    // status VALUE and pin, copied because the writer read them.
    let gen = store(&format!(
        "{}/",
        w.layer().file_name().unwrap().to_str().unwrap()
    ));
    let in_gen = |needle: &str, prefix: &str| {
        holding(&files, needle)
            .iter()
            .any(|f| store(f).starts_with(&format!("{gen}{prefix}")))
    };
    assert!(
        in_gen("Burned", "resources_"),
        "the base's render field is restated on the entry row"
    );
    assert!(
        in_gen("10.1,50.05", "resources_"),
        "the base's pin is restated on the entry row"
    );
    // What the owner wrote under a field group a tier may withhold: tiles,
    // the text index, the grid, the entry row.
    assert!(in_gen("Razed by fire", "tiles_") && in_gen("razed", "text_"));
    assert!(in_gen("13.37", "tiles_") && in_gen("13.37", "grid_") && in_gen("13.37", "resources_"));
    // History and reasons: the fact store.
    assert!(
        in_gen("Gutted by lightning", "memory_facts")
            && in_gen("the lightning tale was wrong", "memory_facts")
            && in_gen("saw the smoke", "memory_facts")
    );
    // A record of a model a tier may withhold: its own files, and the manifest.
    assert!(
        in_gen("Wren Halloway", &format!("resources_{N}"))
            && in_gen(&w.wren, &format!("tiles_{N}"))
    );
    assert!(in_gen(N, "manifest.json"));
    // A base record of such a model: its name is restated.
    assert!(in_gen("Marta", &format!("resources_{N}")));
    // Outside the head: the journal and the emitter's input hold all of it.
    for needle in [
        "Burned",
        "10.1,50.05",
        "Razed by fire",
        "Gutted by lightning",
        "13.37",
        "Wren Halloway",
        "Marta vouched",
    ] {
        let found: Vec<String> = holding(&files, needle).iter().map(|f| store(f)).collect();
        assert!(
            found.iter().any(|f| f == "journal.jsonl"),
            "{needle}: the journal: {found:?}"
        );
        assert!(
            found.iter().any(|f| f.starts_with("src/")),
            "{needle}: the emit input: {found:?}"
        );
    }
    // The layer declares no tier: nothing says what it was written over.
    assert!(manifest(&w.layer())["tier"].is_null());
}

// --------------------------------------------------------------------- 2. cut

/// The cut for a tier that withholds two FIELD GROUPS, made for the tiered
/// head (so base records are restated as it shows them): no file of the copy
/// holds a withheld value, also not one the owner wrote; the copy declares
/// the tier; what the tier keeps is still there and reads over the tiered head.
#[test]
fn c1_a_cut_for_withheld_field_groups_holds_none_of_their_values() {
    let w = bo("c1");
    let head = tiered("groups");
    let out = fixture::scratch("mlt-c1-cut").join("cut");
    let report = w
        .session
        .cut_memory(
            &TierFilter::default(),
            std::slice::from_ref(head),
            &out,
            None,
        )
        .unwrap();
    seen("cut", "field groups: report", &report);
    let files = files_of(&out);
    seen(
        "cut",
        "field groups: the directory",
        files.keys().cloned().collect::<Vec<_>>().join(" "),
    );
    // Before: the layer holds them. After: the copy does not.
    let before = files_of(&w.layer());
    for (what, needle) in group_needles() {
        assert!(
            !holding(&before, &needle).is_empty(),
            "the uncut layer does not hold {what}: the test would prove nothing"
        );
    }
    holds_none("the cut", &out, &group_needles());
    // One head and nothing else: no journal, no emit input, no layer file.
    assert!(
        files
            .keys()
            .all(|f| f.ends_with(".parquet") || f == "manifest.json"),
        "{:?}",
        files.keys()
    );
    assert!(
        !out.parent().unwrap().read_dir().unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("cut-input")),
        "the cut's emit input was left behind"
    );
    // It declares the tier as the tiered head does, and says who it is.
    let m = manifest(&out);
    assert_eq!(
        m["tier"]["exclude_nodegroups"],
        manifest(head)["tier"]["exclude_nodegroups"],
        "{m}"
    );
    assert_eq!(m["tier"]["name"], "field-tier");
    assert_eq!(m["provenance"]["owner_display_name"], "Bo");
    assert_eq!(m["compose"]["mode"], "contribute", "{m}");
    assert_eq!(m["format_version"], manifest(base())["format_version"]);
    // What the tier keeps is in the copy.
    for kept in [
        "Ysolde said so",
        "The Drowned Chapel",
        "under the mere",
        &value(HAUNTED),
        &value(RUIN),
    ] {
        assert!(!holding(&files, kept).is_empty(), "{kept} was cut");
    }
    assert_eq!(report["signed"], false);
    assert_eq!(
        report["left_out"]["facts_under_a_withheld_field_group"], 4,
        "{report}"
    );
    assert_eq!(
        (
            &report["left_out"]["retracted_facts"],
            &report["retracted_facts_written"]
        ),
        (&json!(1), &json!(0)),
        "{report}"
    );
    assert!(
        report["not_inspected"]
            .as_str()
            .is_some_and(|t| t.contains("note")),
        "{report}"
    );
    // Read over the tiered head: no gap, no pin, no render field, and the
    // remembered tag is shown.
    let duck = DuckReader::open_layers_with_policy(&[head.as_path(), out.as_path()], &refusing())
        .expect("the cut opens under a policy that refuses an uncut layer");
    assert!(duck.tier_gaps().is_empty());
    let h = place(1);
    let row = duck
        .render_summaries(std::slice::from_ref(&h))
        .unwrap()
        .remove(&h)
        .unwrap();
    assert_eq!(
        (row.0.as_deref(), row.1, row.3),
        (Some("Hollowmere"), None, None)
    );
    let s = session_under(&[head, &out], refusing()).unwrap();
    let got = call(&s, "get", json!({"id": h})).unwrap().to_string();
    assert!(
        got.contains("Haunted") && got.contains("Ysolde said so") && !got.contains("Burned"),
        "{got}"
    );
    let found = call(&s, "find", json!({"name": "The Drowned Chapel"})).unwrap();
    assert_eq!(
        found["candidates"].as_array().map(Vec::len),
        Some(1),
        "{found}"
    );
    // The memory directory is as it was.
    assert!(holding(&files_of(&w.dir), "Razed by fire").contains(&"journal.jsonl"));
}

/// The same cut given only the exclusion LISTS (no layer to read over): no
/// withheld value either; nothing is restated of a base record's pin or
/// render columns.
#[test]
fn c2_a_cut_from_the_exclusion_lists_alone_restates_no_pin_or_render_column() {
    let w = bo("c2");
    let out = fixture::scratch("mlt-c2-cut").join("cut");
    let report = w
        .session
        .cut_memory(
            &tier(&[], &[group(P, STATUS), group(P, GEOMETRY)]),
            &[],
            &out,
            None,
        )
        .unwrap();
    seen("cut", "field groups, lists only: report", &report);
    holds_none("the cut from lists", &out, &group_needles());
    // Also for a tier that keeps the geometry: the base's pin is not copied.
    let out2 = fixture::scratch("mlt-c2-cut2").join("cut");
    w.session
        .cut_memory(&tier(&[], &[group(P, STATUS)]), &[], &out2, None)
        .unwrap();
    holds_none(
        "the cut from lists, status only",
        &out2,
        &[
            ("the base's pin", "10.1,50.05".into()),
            ("the base's status", "Burned".into()),
            ("a status the owner wrote", "Razed by fire".into()),
        ],
    );
    // The geometry the owner wrote is kept by that tier.
    assert!(!holding(&files_of(&out2), "13.37").is_empty());
    // An existing directory is never written into; no tier is no cut.
    assert!(w
        .session
        .cut_memory(&tier(&[], &[group(P, STATUS)]), &[], &out2, None)
        .unwrap_err()
        .contains("exists"));
    assert!(w
        .session
        .cut_memory(
            &TierFilter::default(),
            &[],
            &fixture::scratch("mlt-c2-none").join("cut"),
            None
        )
        .unwrap_err()
        .contains("no tier"));
    assert!(w
        .session
        .cut_memory(
            &TierFilter::default(),
            &[base().clone()],
            &fixture::scratch("mlt-c2-full").join("cut"),
            None
        )
        .unwrap_err()
        .contains("no tier"));
}

/// No regression of the lost pin for the reader the cut is FOR: under a tier
/// that keeps the geometry, a base record the layer touches keeps the pin the
/// tiered head shows, restated from that head.
#[test]
fn c3_a_cut_made_for_a_head_restates_what_that_head_shows() {
    let w = bo("c3");
    let head = tiered("status");
    let out = fixture::scratch("mlt-c3-cut").join("cut");
    w.session
        .cut_memory(
            &TierFilter::default(),
            std::slice::from_ref(head),
            &out,
            None,
        )
        .unwrap();
    holds_none(
        "the cut",
        &out,
        &[
            ("the base's status", "Burned".into()),
            ("a status the owner wrote", "Razed by fire".into()),
            ("a status of a record the owner made", "Sunken deep".into()),
        ],
    );
    let duck =
        DuckReader::open_layers_with_policy(&[head.as_path(), out.as_path()], &refusing()).unwrap();
    let h = place(1);
    let alone = DuckReader::open_layers(&[head.as_path()])
        .unwrap()
        .render_summaries(std::slice::from_ref(&h))
        .unwrap()
        .remove(&h)
        .unwrap();
    let stacked = duck
        .render_summaries(std::slice::from_ref(&h))
        .unwrap()
        .remove(&h)
        .unwrap();
    assert!(
        alone.1.as_deref().is_some_and(|p| p.contains("10.1,50.05")),
        "the tiered head has the pin: {alone:?}"
    );
    assert_eq!(
        stacked, alone,
        "the record the layer touched reads as the tiered head shows it"
    );
}

/// The cut for a tier that withholds a MODEL: no record of it, made by the
/// owner or restated from the base, no fact, note or id of one, in any file;
/// the manifest does not list the model.
#[test]
fn c4_a_cut_for_a_withheld_model_holds_no_record_of_it() {
    let w = bo("c4");
    let head = tiered("npc");
    let out = fixture::scratch("mlt-c4-cut").join("cut");
    let report = w
        .session
        .cut_memory(
            &TierFilter::default(),
            std::slice::from_ref(head),
            &out,
            None,
        )
        .unwrap();
    seen("cut", "NPC withheld: report", &report);
    let before = files_of(&w.layer());
    for (what, needle) in npc_needles(&w) {
        assert!(
            !holding(&before, &needle).is_empty(),
            "the uncut layer does not hold {what}"
        );
    }
    holds_none("the cut", &out, &npc_needles(&w));
    let m = manifest(&out);
    assert_eq!(m["tier"]["exclude_models"], json!([N]));
    assert!(
        m["models"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["graph_id"] != N),
        "{m}"
    );
    // The Places are all there, with what the owner wrote about them.
    let files = files_of(&out);
    for kept in [
        "Razed by fire",
        "The Drowned Chapel",
        "13.37",
        "Ysolde said so",
    ] {
        assert!(!holding(&files, kept).is_empty(), "{kept} was cut");
    }
    assert_eq!(
        report["left_out"]["facts_of_a_withheld_model"], 4,
        "{report}"
    );
    let duck =
        DuckReader::open_layers_with_policy(&[head.as_path(), out.as_path()], &refusing()).unwrap();
    assert!(duck.tier_gaps().is_empty());
    assert_eq!(
        duck.layer_retracted(1).unwrap().len(),
        1,
        "the history of a kept field is kept"
    );
}

/// Links into a withheld model, in a field the tier KEEPS (`home` may name a
/// Place or an NPC; Place is withheld): the link to a base Place and the link
/// to a Place the owner made are both gone from every file, the link to an
/// NPC in the same value stays, and the note of a fact a link was cut from
/// goes with it.
#[test]
fn c5_a_cut_removes_links_into_a_withheld_model_and_what_was_said_about_them() {
    let mut w = bo("c5");
    let head = tiered("place");
    // Two links remembered and then forgotten: history. One named a Place,
    // one an NPC.
    for (target, note) in [
        (place(2), "Marta wintered at the ford"),
        (npc(3), "Marta lodged with Hroth"),
    ] {
        let v = remember(
            &mut w.session,
            json!({"facts": [{"about": npc(2), "set": {"home": [target]}, "note": note}]}),
        );
        let tile = v["remembered"][0]["tiles"][0]["tile"]
            .as_str()
            .unwrap_or_else(|| panic!("{v}"))
            .to_string();
        remember(
            &mut w.session,
            json!({"forget": [tile], "because": "she moved on"}),
        );
    }
    let out = fixture::scratch("mlt-c5-cut").join("cut");
    let report = w
        .session
        .cut_memory(
            &TierFilter::default(),
            std::slice::from_ref(head),
            &out,
            None,
        )
        .unwrap();
    seen("cut", "Place withheld: report", &report);
    let before = files_of(&w.layer());
    for (what, needle) in place_needles(&w) {
        assert!(
            !holding(&before, &needle).is_empty(),
            "the uncut layer does not hold {what}"
        );
    }
    holds_none("the cut", &out, &place_needles(&w));
    // History: the retracted link to a Place is gone whole (its target's id
    // and its note); the retracted link to an NPC is kept.
    holds_none(
        "the cut's history",
        &out,
        &[
            ("the id of a Place a retracted fact named", place(2)),
            ("that fact's note", "wintered at the ford".into()),
        ],
    );
    assert!(
        !holding(&before, &place(2)).is_empty()
            && !holding(&before, "wintered at the ford").is_empty()
    );
    assert!(!holding(&files_of(&out), "Marta lodged with Hroth").is_empty());
    assert_eq!(report["retracted_facts_written"], 1, "{report}");
    assert_eq!(report["facts_a_link_was_cut_from"], 2, "{report}");
    assert_eq!(manifest(&out)["tier"]["links_cut"], true);
    // Ysolde's home: Alder is left, as a link the reader follows.
    let duck =
        DuckReader::open_layers_with_policy(&[head.as_path(), out.as_path()], &refusing()).unwrap();
    let tiles = duck.resource_tiles(&npc(4)).unwrap();
    let home: Vec<String> = tiles
        .iter()
        .filter(|t| t.nodegroup_id == group(N, HOME))
        .map(|t| serde_json::to_string(&t.data).unwrap())
        .collect();
    assert_eq!(home.len(), 1, "{home:?}");
    assert!(
        home[0].contains(&npc(1)) && !home[0].contains(&place(3)),
        "{home:?}"
    );
    // Hroth's only remembered link was to the chapel: no tile, no fact.
    assert!(duck
        .layer_facts(1)
        .unwrap()
        .iter()
        .all(|f| f.resource_id != npc(3)));
    // What the owner said of NPCs is kept.
    let files = files_of(&out);
    for kept in ["Wren Halloway", "Marta vouched", "nobody speaks to Wren"] {
        assert!(!holding(&files, kept).is_empty(), "{kept} was cut");
    }
}

/// A row cut is in no manifest: a base record the tiered head does not carry
/// is left out of a cut made FOR that head, with every fact about it.
#[test]
fn c6_a_record_the_recipients_head_does_not_show_is_left_out() {
    let w = bo("c6");
    // A head that keeps every model and field but carries Hollowmere only.
    let rows = TierFilter {
        name: "rows".into(),
        exclude_nodegroups: [group(P, PHOTO)].into(),
        include_resources: Some([place(1)].into()),
        ..Default::default()
    };
    let head = publish("t-rows", Some(&rows));
    let out = fixture::scratch("mlt-c6-cut").join("cut");
    let report = w
        .session
        .cut_memory(
            &TierFilter::default(),
            std::slice::from_ref(&head),
            &out,
            None,
        )
        .unwrap();
    seen("cut", "a row cut: report", &report);
    holds_none(
        "the cut",
        &out,
        &[
            (
                "a base record the head does not carry (Cael Tower)",
                place(3),
            ),
            ("a fact about it", "Razed by fire".into()),
            ("a base NPC the head does not carry", npc(2)),
            ("its restated name", "Marta".into()),
        ],
    );
    let files = files_of(&out);
    assert!(
        !holding(&files, &place(1)).is_empty() && !holding(&files, "The Drowned Chapel").is_empty()
    );
}

// ------------------------------------------------------------------- 3. guard

/// The guard at open: a remembered layer that does not declare the tier it
/// is stacked with is reported (permissive) or refused (a policy that does
/// not allow it), in either order of the two layers; a cut copy, a layer
/// over the full base alone, and a tiered head over a full base are not.
#[test]
fn g1_a_remembered_layer_that_does_not_declare_the_stacks_tier_is_reported_or_refused() {
    let w = bo("g1");
    let (head, layer) = (tiered("groups"), w.layer());
    for dirs in [
        vec![head.as_path(), layer.as_path()],
        vec![layer.as_path(), head.as_path()],
        vec![base().as_path(), head.as_path(), layer.as_path()],
    ] {
        let duck = DuckReader::open_layers(&dirs).expect("the permissive policy opens it");
        let gaps = duck.tier_gaps();
        assert_eq!(gaps.len(), 1, "{gaps:?}");
        assert_eq!(gaps[0].layer, layer.display().to_string());
        assert_eq!(gaps[0].nodegroups, {
            let mut g = vec![group(P, GEOMETRY), group(P, STATUS)];
            g.sort();
            g
        });
        assert!(gaps[0].models.is_empty());
        let refused = DuckReader::open_layers_with_policy(&dirs, &refusing())
            .err()
            .expect("refused")
            .to_string();
        seen("guard", "refusal", &refused);
        assert!(
            refused.contains(&layer.display().to_string())
                && refused.contains("does not declare the tier")
                && refused.contains(&group(P, STATUS)),
            "{refused}"
        );
    }
    // The strict policies refuse it too (here they refuse the unsigned
    // fixture first; the switch is what they carry).
    assert!(
        !TrustPolicy::strict([]).allow_untiered_memory
            && !TrustPolicy::strict_any_signer().allow_untiered_memory
            && TrustPolicy::default().allow_untiered_memory
    );
    // The MCP server says so with every answer.
    let s = session(&[head, &layer]);
    let source = s.source(false);
    seen("guard", "source", &source);
    assert!(
        source["layers"][1]["not_cut_for_this_tier"]
            .as_str()
            .is_some_and(|t| t.contains("not protection")),
        "{source}"
    );
    assert!(source["layers"][0].get("not_cut_for_this_tier").is_none());
    assert!(session_under(&[head, &layer], refusing()).is_err());
    // Not flagged: the layer where it was written, and a full base under a tiered head.
    for dirs in [
        vec![base().as_path(), layer.as_path()],
        vec![base().as_path(), head.as_path()],
    ] {
        assert!(DuckReader::open_layers_with_policy(&dirs, &refusing())
            .unwrap()
            .tier_gaps()
            .is_empty());
    }
    // A model tier: the gap names the model.
    let gaps = DuckReader::open_layers(&[tiered("npc").as_path(), layer.as_path()])
        .unwrap()
        .tier_gaps()
        .to_vec();
    assert_eq!(
        (gaps.len(), gaps[0].models.clone()),
        (1, vec![N.to_string()])
    );
    // A copy cut for ONE tier, stacked with ANOTHER that withholds more: a gap
    // for what it does not declare. Stacked with the tier it was cut for: none.
    let out = fixture::scratch("mlt-g1-cut").join("cut");
    w.session
        .cut_memory(
            &TierFilter::default(),
            &[tiered("status").clone()],
            &out,
            None,
        )
        .unwrap();
    assert!(DuckReader::open_layers_with_policy(
        &[tiered("status").as_path(), out.as_path()],
        &refusing()
    )
    .unwrap()
    .tier_gaps()
    .is_empty());
    let gaps = DuckReader::open_layers(&[head.as_path(), out.as_path()])
        .unwrap()
        .tier_gaps()
        .to_vec();
    assert_eq!(
        (gaps.len(), gaps[0].nodegroups.clone()),
        (1, vec![group(P, GEOMETRY)])
    );
    // WHAT THE GUARD CANNOT SEE: the declaration is all it reads. The uncut
    // layer's files under a manifest that claims the tier would pass; that is
    // why an unsigned layer proves nothing, and why this is not protection.
    let forged = fixture::scratch("mlt-g1-forged");
    for e in std::fs::read_dir(&layer).unwrap() {
        let p = e.unwrap().path();
        std::fs::copy(&p, forged.join(p.file_name().unwrap())).unwrap();
    }
    let mut m = manifest(&forged);
    m["tier"] = manifest(head)["tier"].clone();
    std::fs::write(forged.join("manifest.json"), m.to_string()).unwrap();
    match DuckReader::open_layers_with_policy(&[head.as_path(), forged.as_path()], &refusing()) {
        // The manifest's own id no longer matches it: refused as altered, not by the guard.
        Err(e) => seen(
            "guard",
            "a forged declaration",
            format!("refused, as an altered layer: {e}"),
        ),
        Ok(d) => {
            seen(
                "guard",
                "a forged declaration",
                "opens, with no gap reported",
            );
            assert!(d.tier_gaps().is_empty());
        }
    }
}

// -------------------------------------------------------------- 4. write side

/// The write side. A session whose own stack is tiered cannot put a withheld
/// value in its layer: the tool refuses the fields and the model, the base's
/// withheld values are not there to restate, and the layer is EMITTED under
/// the stack's tier, so it declares it. Checked in the files of the whole
/// memory directory (journal and emit input included), over the tiered head
/// alone and over the full base under the tiered head.
#[test]
fn w1_a_layer_written_under_a_tier_holds_nothing_the_tier_withholds() {
    let head = tiered("groups");
    for (label, layers) in [
        ("the tiered head alone", vec![head.as_path()]),
        (
            "the full base under the tiered head",
            vec![base().as_path(), head.as_path()],
        ),
    ] {
        let mut s = session_under(&layers, refusing()).unwrap();
        let dir = fixture::scratch("mlt-w1").join("memory");
        s.attach_memory_named(&dir, None, Some("Cy"))
            .expect("attach");
        remember(
            &mut s,
            json!({"facts": [{"about": place(1), "set": {"tags": "Haunted"}, "note": "heard at the ford"}]}),
        );
        remember(
            &mut s,
            json!({"facts": [{"about": {"new": {"model": "place", "name": "Saltmarsh"}}, "set": {"kind": "Village"}}]}),
        );
        // A replaced value: the history of a field the tier keeps is kept.
        remember(
            &mut s,
            json!({"facts": [{"about": place(3), "set": {"kind": "Ruin"}, "replace": true, "because": "the tower fell"}]}),
        );
        for (args, why) in [
            (
                json!({"facts": [{"about": place(1), "set": {"status": "Rebuilt"}}]}),
                "status",
            ),
            (
                json!({"facts": [{"about": place(3), "set": {"geometry": {"type": "Point", "coordinates": [13.37, 53.21]}}}]}),
                "geometry",
            ),
        ] {
            let e = call_mut(&mut s, "remember", args).expect_err("refused");
            seen("write", &format!("{label}: a write to {why}"), &e);
        }
        let layer = s.memory.as_ref().unwrap().layer().unwrap();
        let needles = [
            ("the base's status", "Burned".to_string()),
            ("the base's pin", "10.1,50.05".to_string()),
            ("a refused status", "Rebuilt".to_string()),
            ("a refused longitude", "13.37".to_string()),
        ];
        holds_none(label, &dir, &needles);
        let m = manifest(&layer);
        assert_eq!(
            m["tier"]["exclude_nodegroups"],
            manifest(head)["tier"]["exclude_nodegroups"],
            "{label}: {m}"
        );
        // Its own stack opens under a policy that refuses an undeclared layer.
        assert!(s.reader.tier_gaps().is_empty(), "{label}");
        let duck = DuckReader::open_layers_with_policy(
            &layers
                .iter()
                .copied()
                .chain([layer.as_path()])
                .collect::<Vec<_>>(),
            &refusing(),
        )
        .unwrap();
        assert_eq!(duck.layer_facts(layers.len()).unwrap().len(), 3, "{label}");
        assert_eq!(
            duck.layer_retracted(layers.len()).unwrap().len(),
            0,
            "{label}: kind was the base's, not a fact of the layer's"
        );
        let got = call(&s, "get", json!({"id": place(1)}))
            .unwrap()
            .to_string();
        assert!(
            got.contains("Haunted") && got.contains("heard at the ford"),
            "{label}: {got}"
        );
        // Replace a fact of the layer's own: the retracted row is written
        // under the tier (it is of a field the tier keeps).
        remember(
            &mut s,
            json!({"facts": [{"about": place(3), "set": {"kind": "Tower"}, "replace": true, "because": "it was rebuilt"}]}),
        );
        let layer = s.memory.as_ref().unwrap().layer().unwrap();
        let duck = DuckReader::open_layers(
            &layers
                .iter()
                .copied()
                .chain([layer.as_path()])
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert_eq!(
            duck.layer_retracted(layers.len()).unwrap().len(),
            1,
            "{label}: history under a tier"
        );
        // Restarted over the same stack: the head is not re-emitted, and is still the tier's.
        drop(duck);
        drop(s);
        let mut again = session_under(&layers, refusing()).unwrap();
        again.attach_memory(&dir, None).expect("re-attach");
        assert_eq!(
            again.memory.as_ref().unwrap().layer().unwrap(),
            layer,
            "{label}: the same generation"
        );
    }
    // A model tier: nothing of the withheld model can be written or named.
    let head = tiered("npc");
    let mut s = session_under(&[head.as_path()], refusing()).unwrap();
    let dir = fixture::scratch("mlt-w1-npc").join("memory");
    s.attach_memory(&dir, None).expect("attach");
    remember(
        &mut s,
        json!({"facts": [{"about": place(1), "set": {"tags": "Haunted"}}]}),
    );
    for args in [
        json!({"facts": [{"about": npc(2), "set": {"standing": "Trusted"}}]}),
        json!({"facts": [{"about": {"new": {"model": "npc", "name": "Wren Halloway"}}, "set": {"standing": "Shunned"}}]}),
    ] {
        let e = call_mut(&mut s, "remember", args).expect_err("refused");
        seen("write", "a write to a withheld model", &e);
    }
    holds_none(
        "a model tier",
        &dir,
        &[
            ("the withheld model's id", N.to_string()),
            ("a refused record", "Wren Halloway".to_string()),
            ("a base NPC", npc(2)),
        ],
    );
    assert_eq!(
        manifest(&s.memory.as_ref().unwrap().layer().unwrap())["tier"]["exclude_models"],
        json!([N])
    );
}

/// A memory directory moved from a full stack to a tiered one is re-emitted
/// under the tier at attach: the HEAD then holds nothing withheld and
/// declares the tier. The journal beside it still does: a memory DIRECTORY
/// is never what is handed on.
#[test]
fn w2_a_directory_attached_under_a_tier_is_re_emitted_under_it() {
    let head = tiered("groups");
    let w = bo("w2");
    // Only the Place facts: a journal with a model the stack has no graph
    // trouble with. (Bo's NPC facts are all readable here; NPC is not withheld.)
    let Written { session, dir, .. } = w;
    drop(session);
    let mut s = session_under(&[head.as_path()], refusing()).unwrap();
    s.attach_memory(&dir, None).expect("attach under the tier");
    let layer = s.memory.as_ref().unwrap().layer().unwrap();
    holds_none("the re-emitted head", &layer, &group_needles());
    assert_eq!(
        manifest(&layer)["tier"]["exclude_nodegroups"],
        manifest(head)["tier"]["exclude_nodegroups"]
    );
    assert!(s.reader.tier_gaps().is_empty());
    let whole = files_of(&dir);
    assert!(
        holding(&whole, "Razed by fire").contains(&"journal.jsonl"),
        "the journal is the owner's and is not cut"
    );
}

// ------------------------------------------------- 5. no regression, untiered

/// An untiered stack is as it was: the layer declares no tier, a base record
/// with a remembered fact keeps its pin and render columns (the lost-pin
/// fix), and the stack has no gap.
#[test]
fn u1_an_untiered_stack_is_unchanged_and_keeps_the_pin() {
    let w = bo("u1");
    let layer = w.layer();
    assert!(manifest(&layer)["tier"].is_null());
    let duck =
        DuckReader::open_layers_with_policy(&[base().as_path(), layer.as_path()], &refusing())
            .unwrap();
    assert!(duck.tier_gaps().is_empty());
    let h = place(1);
    let stacked = duck
        .render_summaries(std::slice::from_ref(&h))
        .unwrap()
        .remove(&h)
        .unwrap();
    let alone = DuckReader::open_layers(&[base().as_path()])
        .unwrap()
        .render_summaries(std::slice::from_ref(&h))
        .unwrap()
        .remove(&h)
        .unwrap();
    assert!(
        alone.1.as_deref().is_some_and(|p| p.contains("10.1,50.05"))
            && alone.3.as_deref() == Some(r#"{"status":"Burned"}"#),
        "{alone:?}"
    );
    assert_eq!(stacked, alone);
    assert_eq!(
        duck.layer_retracted(1).unwrap().len(),
        1,
        "history as before"
    );
}
