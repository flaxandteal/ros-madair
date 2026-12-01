// SPDX-License-Identifier: AGPL-3.0-or-later
//! The semantic channel through the tools: what a guess that names something
//! by MEANING comes back with, that it is never resolved on that evidence,
//! and what a server without the channel says.
//!
//! No model is needed. The supplier is a tiny thesaurus (`Thesaurus` below):
//! words that mean the same thing share an axis, so "bullion" lands on "gold"
//! and "hue" on "Surface Colour" by construction. What is under test is the
//! server's use of the vectors, not an embedding's quality; the real model is
//! measured in `bench/terms/results/vectors.md`.

use ros_madair_duck::TrustPolicy;
use ros_madair_emit::vectors::add_term_vectors;
use ros_madair_format::term_vectors::{Embedder, TermVectorSpace};
use ros_madair_mcp::session::{Config, Session};
use ros_madair_mcp::tools::call;
use serde_json::{json, Value};

#[path = "support/fixture.rs"]
mod fixture;
use fixture::*;

/// Words on one axis mean the same thing. A text is the normalised sum of its
/// words' axes; a word in no row goes to a hashed spare axis.
struct Thesaurus {
    space: TermVectorSpace,
}

const ROWS: [&[&str]; 11] = [
    &["gold", "aurum", "bullion", "ór"],
    &["silver", "argent"],
    &["bronze", "alloy", "copper", "tin"],
    &["material", "materials", "substance", "fabric"],
    &[
        "colour", "colours", "surface", "hue", "tint", "lustrous", "yellow",
    ],
    &["metal", "metals", "metallic"],
    &["date", "built", "constructed", "erected", "year"],
    &["parish", "district", "locality"],
    &["stone", "rock", "masonry"],
    &["plastic", "polymer"],
    &["red", "crimson", "scarlet"],
];
const DIM: usize = 24;

impl Thesaurus {
    fn new(model: &str) -> Self {
        Thesaurus {
            space: TermVectorSpace::new(model, DIM),
        }
    }
}

impl Embedder for Thesaurus {
    fn space(&self) -> &TermVectorSpace {
        &self.space
    }
    fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
        Ok(texts
            .iter()
            .map(|t| {
                let mut v = vec![0f32; DIM];
                for word in t
                    .to_lowercase()
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|w| w.len() > 2)
                {
                    let axis = ROWS
                        .iter()
                        .position(|row| row.contains(&word))
                        .unwrap_or_else(|| {
                            ROWS.len()
                                + word.bytes().map(|b| b as usize).sum::<usize>()
                                    % (DIM - ROWS.len())
                        });
                    // A known word counts for more than an unknown one.
                    v[axis] += if axis < ROWS.len() { 1.0 } else { 0.25 };
                }
                let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                if n > 0.0 {
                    v.iter_mut().for_each(|x| *x /= n);
                } else {
                    v[DIM - 1] = 1.0;
                }
                v
            })
            .collect())
    }
}

fn config(head: &(std::path::PathBuf, std::path::PathBuf)) -> Config {
    Config {
        layers: vec![head.0.clone()],
        graphs: vec![head.1.clone()],
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    }
}

/// A head of the fixture data with term vectors from the thesaurus.
fn vector_head() -> &'static (std::path::PathBuf, std::path::PathBuf) {
    static HEAD: std::sync::OnceLock<(std::path::PathBuf, std::path::PathBuf)> =
        std::sync::OnceLock::new();
    HEAD.get_or_init(|| {
        let head = emit("semantic", None, true, false);
        let input = head.1.parent().unwrap().to_path_buf();
        let (stats, _) =
            add_term_vectors(&head.0, Some(&input), &Thesaurus::new("thesaurus-1")).unwrap();
        assert!(stats.unwrap().labels > 10);
        head
    })
}

fn with_vectors() -> Session {
    let mut s = Session::open(&config(vector_head())).expect("open");
    assert!(s
        .enable_vectors(Box::new(Thesaurus::new("thesaurus-1")))
        .unwrap());
    s
}

fn without_model() -> Session {
    Session::open(&config(vector_head())).expect("open")
}

fn ok(s: &Session, tool: &str, args: Value) -> Value {
    call(s, tool, args.clone()).unwrap_or_else(|e| panic!("{tool} {args}: {e}"))
}

fn slot<'a>(v: &'a Value, name: &str) -> &'a Value {
    v["needs_choice"]
        .as_array()
        .and_then(|a| a.iter().find(|s| s["slot"] == name))
        .unwrap_or_else(|| panic!("no pending slot {name} in {v}"))
}

fn material(value: Value) -> Value {
    json!({"model": "Site", "where": {"concept": {"path": "material", "value": value}}})
}

#[test]
fn a_term_named_by_meaning_is_offered_with_its_path_and_never_resolved() {
    let s = with_vectors();
    // "bullion" is the label of nothing; its vector is gold's.
    let v = ok(&s, "query", material(json!({"guess": "bullion"})));
    assert_eq!(v["status"], "needs_choice", "{v}");
    let pending = slot(&v, "where.concept.value");
    assert_eq!(
        pending["status"], "unmatched",
        "a vector match must not resolve: {pending}"
    );
    let c = pending["candidates"].as_array().unwrap();
    // The two golds of this field's vocabulary lead, told apart by their paths.
    let lead: Vec<(&str, &str, &str)> = c[..2]
        .iter()
        .map(|x| {
            (
                x["id"].as_str().unwrap(),
                x["path"].as_str().unwrap(),
                x["match"].as_str().unwrap(),
            )
        })
        .collect();
    assert!(
        lead.contains(&(GOLD_METAL, "Materials > metal > gold", "label-vector")),
        "{lead:?}"
    );
    assert!(
        lead.contains(&(GOLD_PLASTIC, "Materials > plastic > gold", "label-vector")),
        "{lead:?}"
    );
    // Scope still filters: gold the colour is not in `material`'s vocabulary.
    assert!(c.iter().all(|x| x["id"] != GOLD_COLOUR));
    assert!(pending["note"]
        .as_str()
        .unwrap()
        .contains("none was chosen"));
    assert_eq!(v["semantic"]["model"], "thesaurus-1");
    assert!(v["semantic"]["label_vectors"].as_u64().unwrap() > 10);

    // The same guess with no model: today's answer, and it says the channel is absent.
    let plain = without_model();
    let v0 = ok(&plain, "query", material(json!({"guess": "bullion"})));
    let c0 = slot(&v0, "where.concept.value")["candidates"]
        .as_array()
        .unwrap()
        .clone();
    assert!(
        c0.iter().all(|x| x.get("match").is_none()),
        "no `match` without the channel"
    );
    assert!(
        v0["semantic"].as_str().unwrap().starts_with("absent: "),
        "{}",
        v0["semantic"]
    );
    assert!(v0["semantic"].as_str().unwrap().contains("spelling only"));
}

#[test]
fn a_description_shaped_guess_leads_with_scope_notes() {
    let s = with_vectors();
    // Three content words, none of them a label: the router reads a description.
    let v = ok(
        &s,
        "query",
        material(json!({"guess": "alloy of copper and tin"})),
    );
    let pending = slot(&v, "where.concept.value");
    assert_eq!(pending["status"], "unmatched");
    let first = &pending["candidates"][0];
    assert_eq!(first["id"], BRONZE, "{pending}");
    assert_eq!(first["match"], "note-vector");
    assert_eq!(first["matched"], "scope note");
    // Flagged as a description by the caller: the note channel only.
    let v = ok(
        &s,
        "query",
        material(json!({"guess": "alloy of copper and tin", "kind": "description"})),
    );
    let pending = slot(&v, "where.concept.value");
    assert_eq!(pending["status"], "described");
    assert_eq!(pending["candidates"][0]["id"], BRONZE);
    assert_eq!(pending["candidates"][0]["match"], "note-vector");
}

#[test]
fn spelling_still_decides_what_resolves() {
    let s = with_vectors();
    let plain = without_model();
    // An exact name with a hint resolves to the same concept either way.
    for session in [&s, &plain] {
        let v = ok(
            session,
            "query",
            material(json!({"guess": "gold", "under": "metal"})),
        );
        assert_eq!(v["count"], 1, "{v}");
        assert_eq!(v["resolved_as"]["where"]["concept"]["value"], GOLD_METAL);
    }
    // A bare homonym is still a tie, with exactly its senses.
    let v = ok(&s, "query", material(json!({"guess": "gold"})));
    let pending = slot(&v, "where.concept.value");
    assert_eq!(pending["status"], "ambiguous");
    assert_eq!(pending["candidates"].as_array().unwrap().len(), 2);
    // A synonym the head stores resolves on its spelling.
    let v = ok(&s, "query", material(json!({"guess": "aurum"})));
    assert_eq!(
        v["resolved_as"]["where"]["concept"]["value"], GOLD_METAL,
        "{v}"
    );
    // A misspelling too.
    let v = ok(&s, "query", material(json!({"guess": "sliver"})));
    assert_eq!(v["resolved_as"]["where"]["concept"]["value"], SILVER, "{v}");
}

#[test]
fn a_list_of_names_is_explained_by_the_same_rule_and_a_shortlist_says_what_contains_what() {
    let s = with_vectors();
    // "bullion" means gold to the model and is the label of nothing; "silver"
    // is a label. The list resolves through silver, and bullion ALONE is
    // reported as matching nothing: a vector does not make it "another match".
    let v = ok(
        &s,
        "query",
        material(json!({"guess": ["bullion", "silver"]})),
    );
    assert_eq!(v["resolved_as"]["where"]["concept"]["value"], SILVER, "{v}");
    let slot_out = v["resolved_as"]["slots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["slot"] == "where.concept.value")
        .unwrap();
    assert_eq!(slot_out["used"], "silver", "{slot_out}");
    assert_eq!(slot_out["no_match"], json!(["bullion"]), "{slot_out}");
    assert!(slot_out.get("other_match").is_none(), "{slot_out}");

    // A list by meaning that holds a term and its broader term says so.
    let v = ok(&s, "query", material(json!({"guess": "metallic bullion"})));
    let pending = slot(&v, "where.concept.value");
    assert_eq!(pending["status"], "unmatched", "{pending}");
    let c = pending["candidates"].as_array().unwrap();
    let metal = c
        .iter()
        .find(|x| x["id"] == METAL)
        .unwrap_or_else(|| panic!("metal is listed: {pending}"));
    let gold = c
        .iter()
        .find(|x| x["id"] == GOLD_METAL)
        .unwrap_or_else(|| panic!("gold is listed: {pending}"));
    assert!(
        metal["contains"]
            .as_array()
            .unwrap()
            .contains(&json!(GOLD_METAL)),
        "{metal}"
    );
    assert!(
        gold["within"].as_array().unwrap().contains(&json!(METAL)),
        "{gold}"
    );
    assert!(pending["note"]
        .as_str()
        .unwrap()
        .contains("broader terms of others"));
}

#[test]
fn a_field_named_by_meaning_is_offered_not_taken() {
    let s = with_vectors();
    // "hue" is no field's name or alias; "Surface Colour" means it.
    let v = ok(
        &s,
        "query",
        json!({"model": "Site", "where": {"concept": {"path": {"guess": "hue"}, "value": "red"}}}),
    );
    assert_eq!(v["status"], "needs_choice", "{v}");
    let pending = slot(&v, "where.concept.path");
    assert_eq!(pending["status"], "unmatched");
    let first = &pending["candidates"][0];
    assert_eq!(first["id"], "finish", "{pending}");
    assert_eq!(first["match"], "label-vector");
    assert_eq!(
        first["path"],
        "Site > Surface Colour group > Surface Colour"
    );
    // Only fields the condition can take are offered (concept fields).
    assert!(pending["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["filter"] == "concept"));
    // And a model: "locality" for Parish.
    let v = ok(&s, "query", json!({"model": {"guess": "locality"}}));
    let pending = slot(&v, "model");
    assert_eq!(pending["status"], "unmatched");
    assert_eq!(pending["candidates"][0]["label"], "Parish", "{pending}");
    assert_eq!(pending["candidates"][0]["match"], "label-vector");
    // The field's exact alias still resolves, as ever.
    let v = ok(
        &s,
        "query",
        json!({"model": "Site", "where": {"concept": {"path": "finish", "value": "red"}}}),
    );
    assert_eq!(v["count"], 1);
}

#[test]
fn browse_takes_a_description() {
    let s = with_vectors();
    // The nearest fields of a model.
    let v = ok(
        &s,
        "browse",
        json!({"model": "Site", "describe": "year it was erected"}),
    );
    assert_eq!(v["fields"][0]["id"], "built", "{v}");
    assert_eq!(v["fields"][0]["match"], "label-vector");
    assert_eq!(v["semantic"]["model"], "thesaurus-1");
    // The nearest terms of one field's vocabulary, with counts.
    let v = ok(
        &s,
        "browse",
        json!({"model": "Site", "field": "material", "describe": "masonry"}),
    );
    let first = &v["concepts"][0];
    assert_eq!(first["id"], STONE, "{v}");
    assert_eq!(first["match"], "label-vector");
    assert_eq!(first["in_scope"], "declared");
    assert!(first.get("records").is_some());
    // Anywhere: terms of the whole vocabulary and fields of every model.
    let v = ok(&s, "browse", json!({"describe": "scarlet", "limit": 3}));
    assert_eq!(v["concepts"][0]["id"], RED, "{v}");
    // (The toy space is orthogonal: only what shares an axis scores at all.)
    assert!((1..=3).contains(&v["concepts"].as_array().unwrap().len()));
    assert!(v["fields"].as_array().unwrap().len() <= 3);
    assert!(v["counts"]
        .as_str()
        .unwrap()
        .contains("none without a field"));

    // Without the channel the same call still answers, by spelling and BM25,
    // and says so.
    let plain = without_model();
    let v = ok(
        &plain,
        "browse",
        json!({"model": "Site", "field": "material", "describe": "alloy of copper and tin"}),
    );
    assert_eq!(v["concepts"][0]["id"], BRONZE, "{v}");
    assert_eq!(v["concepts"][0]["match"], "note-bm25");
    assert!(v["semantic"].as_str().unwrap().starts_with("absent: "));
    // The tier's field cut applies: a cut field is not listed.
    let tier = Session::open(&config(tiered())).unwrap();
    let v = ok(
        &tier,
        "browse",
        json!({"model": "Site", "describe": "secret"}),
    );
    assert!(
        v["fields"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["id"] != "secret"),
        "{v}"
    );
}

#[test]
fn a_model_the_layers_were_not_embedded_with_leaves_the_channel_absent_and_says_why() {
    let mut s = Session::open(&config(vector_head())).expect("open");
    let active = s
        .enable_vectors(Box::new(Thesaurus::new("another-model")))
        .unwrap();
    assert!(!active);
    let status = s.semantic.status_json();
    let text = status.as_str().unwrap();
    assert!(text.starts_with("absent: "), "{text}");
    assert!(
        text.contains("embedded with model 'thesaurus-1', not 'another-model'"),
        "{text}"
    );
    // And it behaves as a server with no model.
    let v = ok(&s, "query", material(json!({"guess": "bullion"})));
    let pending = slot(&v, "where.concept.value");
    assert!(pending["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c.get("match").is_none()));

    // A head with no vector file at all.
    let mut bare = Session::open(&config(base())).expect("open");
    assert!(!bare
        .enable_vectors(Box::new(Thesaurus::new("thesaurus-1")))
        .unwrap());
    assert!(bare
        .semantic
        .status_json()
        .as_str()
        .unwrap()
        .contains("no layer carries term vectors"));
}

#[test]
fn overview_says_whether_the_channel_is_there() {
    let v = ok(&with_vectors(), "overview", json!({}));
    assert_eq!(v["semantic"]["model"], "thesaurus-1");
    let v = ok(&without_model(), "overview", json!({}));
    assert!(v["semantic"].as_str().unwrap().starts_with("absent: "));
}

// ------------------------------------------------------------ nothing close

/// The thesaurus with the fault of a real model built in: a word it does not
/// know is SPELT OUT. `redolence` is cut into `red` + `olence` and lands on
/// the axis of `red`, so its nearest label is its lookalike, as `perspex`
/// lands on `perspiration` under a WordPiece model. It says how it cuts a
/// text (`pieces`) and where its similarities stop meaning anything
/// (`floors`), each of which can be switched off to show what it is for.
struct Speller {
    space: TermVectorSpace,
    says_pieces: bool,
    says_floors: bool,
}

impl Speller {
    fn new(says_pieces: bool, says_floors: bool) -> Self {
        Speller {
            space: TermVectorSpace::new("speller-1", DIM),
            says_pieces,
            says_floors,
        }
    }

    /// A word as the model reads it: itself when it knows it, else the known
    /// word it starts with and the rest, else three letters at a time.
    fn cut(word: &str) -> Vec<String> {
        if ROWS.iter().any(|row| row.contains(&word)) {
            return vec![word.to_string()];
        }
        let known = ROWS
            .iter()
            .flat_map(|row| row.iter())
            .filter(|k| k.len() >= 3 && word.starts_with(**k))
            .max_by_key(|k| k.len());
        match known {
            Some(k) => vec![k.to_string(), word[k.len()..].to_string()],
            None => word
                .as_bytes()
                .chunks(3)
                .map(|c| String::from_utf8_lossy(c).into_owned())
                .collect(),
        }
    }

    fn words(text: &str) -> Vec<String> {
        text.to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(String::from)
            .collect()
    }
}

impl Embedder for Speller {
    fn space(&self) -> &TermVectorSpace {
        &self.space
    }
    fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
        // Each word stands for its first piece: a known word for itself, a
        // lookalike for the word it starts with.
        let spelt: Vec<String> = texts
            .iter()
            .map(|t| {
                Self::words(t)
                    .iter()
                    .map(|w| Self::cut(w)[0].clone())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        let refs: Vec<&str> = spelt.iter().map(String::as_str).collect();
        Thesaurus::new("speller-1").embed(&refs)
    }
    fn pieces(&self, text: &str) -> Option<Vec<Vec<String>>> {
        self.says_pieces
            .then(|| Self::words(text).iter().map(|w| Self::cut(w)).collect())
    }
    fn floors(&self) -> Option<(f32, f32)> {
        self.says_floors.then_some((0.7, 0.7))
    }
}

fn speller_head() -> &'static (std::path::PathBuf, std::path::PathBuf) {
    static HEAD: std::sync::OnceLock<(std::path::PathBuf, std::path::PathBuf)> =
        std::sync::OnceLock::new();
    HEAD.get_or_init(|| {
        let head = emit("semantic-floor", None, true, false);
        let input = head.1.parent().unwrap().to_path_buf();
        add_term_vectors(&head.0, Some(&input), &Speller::new(true, true)).unwrap();
        head
    })
}

fn speller(says_pieces: bool, says_floors: bool) -> Session {
    let mut s = Session::open(&config(speller_head())).expect("open");
    assert!(s
        .enable_vectors(Box::new(Speller::new(says_pieces, says_floors)))
        .unwrap());
    s
}

fn finish(value: Value) -> Value {
    json!({"model": "Site", "where": {"concept": {"path": "finish", "value": value}}})
}

fn ids(pending: &Value) -> Vec<&str> {
    pending["candidates"]
        .as_array()
        .map(|a| a.iter().map(|c| c["id"].as_str().unwrap()).collect())
        .unwrap_or_default()
}

#[test]
fn a_lookalike_of_a_word_the_model_does_not_know_is_not_offered_as_a_match_by_meaning() {
    // The fault: with no floor and no word pieces, `redolence` comes back
    // with `red` as a match by MEANING (its vector is red's, by spelling).
    let before = speller(false, false);
    let v = ok(&before, "query", finish(json!({"guess": "redolence"})));
    let pending = slot(&v, "where.concept.value");
    assert_eq!(pending["status"], "unmatched", "{pending}");
    assert_eq!(pending["candidates"][0]["id"], RED, "{pending}");
    assert_eq!(
        pending["candidates"][0]["match"], "label-vector",
        "{pending}"
    );
    assert!(before.semantic.status_json()["floor"]
        .as_str()
        .unwrap()
        .starts_with("none"));

    // A floor alone does not help: the lookalike's similarity is as high as
    // a synonym's. That is what makes it a fault and not noise.
    let floored = speller(false, true);
    let v = ok(&floored, "query", finish(json!({"guess": "redolence"})));
    assert_eq!(
        slot(&v, "where.concept.value")["candidates"][0]["id"],
        RED,
        "{v}"
    );

    // With the pieces: `red` accounts for the guess by a shared piece of a
    // word the model had to cut up, so its similarity is no evidence of
    // meaning, and nothing else is near. The answer says so and lists nothing.
    let s = speller(true, true);
    let v = ok(&s, "query", finish(json!({"guess": "redolence"})));
    assert_eq!(v["status"], "needs_choice", "{v}");
    let pending = slot(&v, "where.concept.value");
    assert_eq!(pending["status"], "unmatched", "{pending}");
    assert!(ids(pending).is_empty(), "{pending}");
    let note = pending["note"].as_str().unwrap();
    assert!(
        note.contains("NOTHING CLOSE") && note.contains("other names"),
        "{note}"
    );
    assert_eq!(v["semantic"]["floor"]["label"], json!(0.7f32), "{v}");

    // What the model DOES know is offered as before: a synonym above the
    // floor, by meaning, and still never resolved.
    let v = ok(&s, "query", finish(json!({"guess": "scarlet"})));
    let pending = slot(&v, "where.concept.value");
    assert_eq!(pending["status"], "unmatched", "{pending}");
    assert_eq!(ids(pending), [RED], "{pending}");
    assert_eq!(pending["candidates"][0]["match"], "label-vector");
    assert!(
        pending["note"]
            .as_str()
            .unwrap()
            .contains("none was chosen"),
        "{pending}"
    );
    // … and a misspelling resolves on its spelling, as it always did.
    let v = ok(&s, "query", material(json!({"guess": "sliver"})));
    assert_eq!(v["resolved_as"]["where"]["concept"]["value"], SILVER, "{v}");
}

#[test]
fn a_guess_near_nothing_is_answered_nothing_close_on_every_path() {
    let s = speller(true, true);
    // Words the model knows nothing about and that look like nothing here.
    let v = ok(&s, "query", material(json!({"guess": "Sable Wren"})));
    let pending = slot(&v, "where.concept.value");
    assert_eq!(pending["status"], "unmatched", "{pending}");
    assert!(ids(pending).is_empty(), "{pending}");
    assert!(
        pending["note"].as_str().unwrap().contains("NOTHING CLOSE"),
        "{pending}"
    );
    // Called a description: unmatched, not an empty `described`.
    let v = ok(
        &s,
        "query",
        material(json!({"guess": "a treaty signed after the war", "kind": "description"})),
    );
    let pending = slot(&v, "where.concept.value");
    assert_eq!(pending["status"], "unmatched", "{pending}");
    assert!(ids(pending).is_empty(), "{pending}");
    assert!(
        pending["note"]
            .as_str()
            .unwrap()
            .contains("nothing is listed"),
        "{pending}"
    );
    // A description that IS near a scope note is listed as before.
    let v = ok(
        &s,
        "query",
        material(json!({"guess": "alloy of copper and tin", "kind": "description"})),
    );
    let pending = slot(&v, "where.concept.value");
    assert_eq!(pending["status"], "described", "{pending}");
    assert_eq!(pending["candidates"][0]["id"], BRONZE, "{pending}");
    // A field nobody modelled.
    let v = ok(
        &s,
        "query",
        json!({"model": "Site", "where": {"concept": {"path": {"guess": "horoscope"}, "value": "red"}}}),
    );
    let pending = slot(&v, "where.concept.path");
    assert_eq!(pending["status"], "unmatched", "{pending}");
    assert!(ids(pending).is_empty(), "{pending}");
    assert!(
        pending["note"].as_str().unwrap().contains("NOTHING CLOSE"),
        "{pending}"
    );
    // `browse` by description: empty lists, and it says that is the answer.
    let v = ok(
        &s,
        "browse",
        json!({"model": "Site", "field": "material", "describe": "Sable Wren"}),
    );
    assert!(v["concepts"].as_array().unwrap().is_empty(), "{v}");
    assert_eq!(v["nothing_close"], true, "{v}");
    let v = ok(
        &s,
        "browse",
        json!({"model": "Site", "field": "material", "describe": "masonry"}),
    );
    assert_eq!(v["concepts"][0]["id"], STONE, "{v}");
    assert_eq!(v["nothing_close"], false, "{v}");
}
