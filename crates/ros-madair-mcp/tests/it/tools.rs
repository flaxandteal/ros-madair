// SPDX-License-Identifier: AGPL-3.0-or-later
//! The four tools, in process (no stdio), against the fixture head: what
//! resolves, what comes back as a choice, and what is refused. The data and
//! every expected count are in `support/fixture.rs`.

use ros_madair_duck::TrustPolicy;
use ros_madair_mcp::session::{Config, Session};
use ros_madair_mcp::tools::call;
use serde_json::{json, Value};

use crate::fixture;
use fixture::*;

fn open(head: &(std::path::PathBuf, std::path::PathBuf)) -> Session {
    Session::open(&Config {
        layers: vec![head.0.clone()],
        graphs: vec![head.1.clone()],
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
    .expect("open")
}

fn ok(s: &Session, tool: &str, args: Value) -> Value {
    call(s, tool, args.clone()).unwrap_or_else(|e| panic!("{tool} {args}: {e}"))
}

fn ids(v: &Value) -> Vec<String> {
    v["results"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| r["id"].as_str().unwrap().to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn slot<'a>(v: &'a Value, name: &str) -> &'a Value {
    v["needs_choice"]
        .as_array()
        .and_then(|a| a.iter().find(|s| s["slot"] == name))
        .unwrap_or_else(|| panic!("no pending slot {name} in {v}"))
}

fn candidate_ids(slot: &Value) -> Vec<String> {
    let mut v: Vec<String> = slot["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_string())
        .collect();
    v.sort();
    v
}

#[test]
fn overview_lists_models_links_and_vocabularies_without_reading_records() {
    let s = open(base());
    let v = ok(&s, "overview", json!({}));
    let models = v["models"].as_array().unwrap();
    assert_eq!(models.len(), 3);
    let site_m = models.iter().find(|m| m["name"] == "Site").unwrap();
    assert_eq!(site_m["id"], G_SITE);
    assert_eq!(site_m["records"], 5);
    assert_eq!(site_m["classes"][0], format!("{CRM}E27_Site"));
    let rel = v["relationships"].as_array().unwrap();
    assert!(rel.iter().any(|r| r["from"] == "Site"
        && r["field"] == "parish"
        && r["to"] == "Parish"
        && r["links"] == 3));
    assert!(rel.iter().any(|r| r["from"] == "Person"
        && r["field"] == "lives_in"
        && r["to"] == "Parish"
        && r["links"] == 1));
    let vocab = v["vocabularies"].as_array().unwrap();
    assert!(vocab
        .iter()
        .any(|c| c["label"] == "Materials" && c["concepts"] == 7));
    assert!(vocab
        .iter()
        .any(|c| c["label"] == "Colours" && c["concepts"] == 2));
    assert_eq!(v["text_search"], true);
    assert_eq!(v["source"]["layers"][0]["trust"], "unsigned");
}

#[test]
fn exact_references_run_unchanged() {
    let s = open(base());
    let v = ok(
        &s,
        "query",
        json!({"model": G_SITE, "where": {"concept": {"path": "material", "op": "is", "value": METAL}}}),
    );
    assert_eq!(v["count"], 1);
    assert_eq!(ids(&v), [site(4)]);
    // Echoed as given: no slot was guessed.
    assert!(v["resolved_as"].get("slots").is_none());
    assert_eq!(v["resolved_as"]["where"]["concept"]["value"], METAL);
    assert_eq!(v["resolved_as"]["where"]["concept"]["op"], "is");
    assert_eq!(v["resolved_as"]["names"][METAL], "metal");
    // The slug and the name are exact references too, and the default operator
    // includes narrower terms.
    for model in ["site", "Site"] {
        let v = ok(
            &s,
            "query",
            json!({"model": model, "where": {"concept": {"path": "material", "value": METAL}}}),
        );
        assert_eq!(v["count"], 3, "{model}");
        assert_eq!(v["resolved_as"]["model"], G_SITE);
    }
}

#[test]
fn guesses_resolve_and_the_answer_says_how() {
    let s = open(base());
    let v = ok(
        &s,
        "query",
        json!({"model": {"guess": "sites"},
               "where": {"concept": {"path": {"guess": "building material", "property": "P45"},
                                     "value": {"guess": "aurum", "under": "metals"}}}}),
    );
    assert_eq!(v["count"], 1, "{v}");
    assert_eq!(ids(&v), [site(1)]);
    assert_eq!(v["results"][0]["name"], "Gold Hall");
    let r = &v["resolved_as"];
    assert_eq!(r["model"], G_SITE);
    assert_eq!(
        r["where"]["concept"],
        json!({"path": "material", "op": "descendant_or_self_of", "value": GOLD_METAL})
    );
    let slots = r["slots"].as_array().unwrap();
    let value = slots
        .iter()
        .find(|x| x["slot"] == "where.concept.value")
        .unwrap();
    assert_eq!(value["id"], GOLD_METAL);
    assert_eq!(value["label"], "gold");
    assert_eq!(value["path"], "Materials > metal > gold");
    assert_eq!(value["records"], 1);
    assert!(
        value["matched"]
            .as_str()
            .unwrap()
            .contains("alternative label \"aurum\""),
        "{value}"
    );
    let field = slots
        .iter()
        .find(|x| x["slot"] == "where.concept.path")
        .unwrap();
    assert_eq!(field["id"], "material");
    assert!(
        field["matched"]
            .as_str()
            .unwrap()
            .contains("property P45 consists of"),
        "{field}"
    );
    // The echo is itself a valid request and gives the same answer.
    let again = ok(
        &s,
        "query",
        json!({"model": r["model"], "where": r["where"]}),
    );
    assert_eq!(ids(&again), ids(&v));
}

#[test]
fn the_same_label_in_two_branches_is_ambiguous_and_nothing_runs() {
    let s = open(base());
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": "gold"}}}}),
    );
    assert_eq!(v["status"], "needs_choice");
    assert!(v.get("count").is_none() && v.get("results").is_none());
    let sl = slot(&v, "where.concept.value");
    assert_eq!(sl["status"], "ambiguous");
    // The metal and the plastic; NOT the colour, which is outside this field.
    assert_eq!(candidate_ids(sl), [GOLD_METAL, GOLD_PLASTIC]);
    let metal = sl["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == GOLD_METAL)
        .unwrap();
    assert_eq!(metal["path"], "Materials > metal > gold");
    assert_eq!(metal["records"], 1);
    assert_eq!(metal["in_scope"], "declared+observed");
    assert_eq!(metal["matched"], "preferred label");
    // A hint settles it; so does the field's scope on the other field.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": "gold", "under": "plastic"}}}}),
    );
    assert_eq!(ids(&v), [site(2)]);
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "finish", "value": {"guess": "gold"}}}}),
    );
    assert_eq!(ids(&v), [site(3)]);
    assert_eq!(v["resolved_as"]["where"]["concept"]["value"], GOLD_COLOUR);
}

#[test]
fn caller_alternatives_reach_a_term_no_single_name_does() {
    let s = open(base());
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": ["argentum", "silver", "white metal"]}}}}),
    );
    assert_eq!(ids(&v), [site(3)], "{v}");
    let value = &v["resolved_as"]["slots"][0];
    assert_eq!(value["id"], SILVER);
    assert!(
        value["matched"]
            .as_str()
            .unwrap()
            .contains("via \"silver\""),
        "{value}"
    );
    // Alternatives that reach two different terms equally are a tie.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": ["silver", "bronze"]}}}}),
    );
    assert_eq!(
        candidate_ids(slot(&v, "where.concept.value")),
        [SILVER, BRONZE]
    );
}

#[test]
fn an_unmatched_term_lists_the_field_vocabulary_and_points_at_browse() {
    let s = open(base());
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": "zirconium"}}}}),
    );
    let sl = slot(&v, "where.concept.value");
    assert_eq!(sl["status"], "unmatched");
    // Recall first: the whole (small) vocabulary of the field, never the colours.
    assert_eq!(sl["candidates"].as_array().unwrap().len(), 7);
    assert!(!candidate_ids(sl).contains(&RED.to_string()));
    assert!(sl["note"].as_str().unwrap().contains("`browse`"), "{sl}");
    // A term of another vocabulary: said, not offered.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": "red"}}}}),
    );
    let sl = slot(&v, "where.concept.value");
    assert_eq!(sl["status"], "unmatched");
    assert!(
        sl["note"]
            .as_str()
            .unwrap()
            .contains("outside this field's scope"),
        "{sl}"
    );
    assert!(!candidate_ids(sl).contains(&RED.to_string()));
}

#[test]
fn a_description_is_matched_against_scope_notes_and_never_resolved() {
    let s = open(base());
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": "the precious yellow metal", "kind": "description"}}}}),
    );
    let sl = slot(&v, "where.concept.value");
    assert_eq!(sl["status"], "described");
    assert_eq!(sl["candidates"][0]["id"], GOLD_METAL);
    assert_eq!(sl["candidates"][0]["matched"], "scope note");
    // No scope notes at all (a head without the labels file): said, not guessed.
    let b = open(bare());
    let v = ok(
        &b,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": "the precious yellow metal", "kind": "description"}}}}),
    );
    let sl = slot(&v, "where.concept.value");
    assert_eq!(sl["status"], "unmatched");
    assert!(sl["candidates"].as_array().unwrap().is_empty());
    assert!(
        sl["note"].as_str().unwrap().contains("no scope notes"),
        "{sl}"
    );
}

#[test]
fn an_empty_result_counts_each_condition_and_names_the_nearest_broader_term() {
    let s = open(base());
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"all": [
            {"concept": {"path": "material", "value": {"guess": "bronze"}}},
            {"range": {"path": {"guess": "date built"}, "from": "1800", "to": "1900"}}
        ]}}),
    );
    assert_eq!(v["count"], 0);
    let e = &v["empty"];
    assert_eq!(e["model_records"], 5);
    let c = e["conditions"].as_array().unwrap();
    assert_eq!(c.len(), 2);
    assert_eq!(c[0]["count"], 0);
    assert_eq!(
        c[0]["broader"],
        json!({"id": METAL, "label": "metal", "records": 3})
    );
    assert_eq!(c[1]["count"], 1, "only Gold Hall (1850) is in 1800-1900");
    // Two conditions that each match, but never together.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"all": [
            {"concept": {"path": "material", "value": SILVER}},
            {"range": {"path": "built", "from": "1800"}}
        ]}}),
    );
    assert_eq!(v["count"], 0);
    assert_eq!(v["empty"]["conditions"][0]["count"], 1);
    assert_eq!(v["empty"]["conditions"][1]["count"], 2);
    assert!(
        v["empty"]["note"]
            .as_str()
            .unwrap()
            .contains("no record matches all"),
        "{v}"
    );
}

#[test]
fn count_limit_and_paging() {
    let s = open(base());
    let v = ok(&s, "query", json!({"model": "site", "limit": 2}));
    assert_eq!(v["count"], 5);
    assert_eq!(ids(&v), [site(1), site(2)]);
    assert_eq!(v["more"], 3);
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "limit": 2, "offset": 4}),
    );
    assert_eq!(ids(&v), [site(5)]);
    assert!(v.get("more").is_none());
    for args in [
        json!({"model": "site", "count_only": true}),
        json!({"model": "site", "limit": 0}),
    ] {
        let v = ok(&s, "query", args);
        assert_eq!(v["count"], 5);
        assert!(v.get("results").is_none());
    }
}

#[test]
fn hops_text_and_facets() {
    let s = open(base());
    // The hop's model is left out: `parish` reaches only Parish.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"on_link": {"path": {"guess": "parish"}, "where": {"resource": {"ids": [parish(1)]}}}}}),
    );
    assert_eq!(ids(&v), [site(1), site(3)], "{v}");
    assert_eq!(v["resolved_as"]["where"]["on_link"]["model"], G_PARISH);
    // The reverse hop: parishes that a gold-metal site falls within.
    let v = ok(
        &s,
        "query",
        json!({"model": "parish", "where": {"on_backlink": {"path": "parish", "model": {"guess": "site"},
               "where": {"concept": {"path": "material", "value": {"guess": "gold", "under": "metal"}}}}}}),
    );
    assert_eq!(ids(&v), [parish(1)], "{v}");
    assert_eq!(v["results"][0]["name"], "Ardmore");
    // A hop that cannot exist is refused with what the field does reach.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"on_link": {"path": "parish", "model": {"guess": "person"}, "where": {"resource": {"ids": [person(1)]}}}}}),
    );
    let sl = slot(&v, "where.on_link.model");
    assert!(
        sl["note"]
            .as_str()
            .unwrap()
            .contains("no link through Site.parish reaches Person"),
        "{sl}"
    );
    assert_eq!(candidate_ids(sl), [G_PARISH]);
    // Text (the head has a text index) and a facet over the matches.
    let v = ok(&s, "query", json!({"model": "site", "text": "gold hall"}));
    assert_eq!(ids(&v), [site(1)]);
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "count_only": true, "facets": [{"concept": {"field": {"guess": "material"}}}, {"link": {"field": "parish"}}]}),
    );
    let f = v["facets"].as_array().unwrap();
    let buckets = f[0]["buckets"].as_array().unwrap();
    assert_eq!(
        buckets[0],
        json!({"id": METAL, "label": "metal", "count": 3})
    );
    assert_eq!(f[0]["missing"], 1);
    assert!(f[1]["buckets"]
        .as_array()
        .unwrap()
        .contains(&json!({"id": parish(1), "name": "Ardmore", "count": 2})));
}

#[test]
fn structure_checks_refuse_with_a_reason() {
    let s = open(base());
    // The operator does not fit the field's type.
    let e = call(
        &s,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "built", "value": "x"}}}),
    )
    .unwrap_err();
    assert!(
        e.contains("'built' is a date field") && e.contains("needs a concept or reference field"),
        "{e}"
    );
    assert!(e.contains("material"), "names fields that would fit: {e}");
    // A text condition on a head with no text index.
    let b = open(bare());
    let e = call(&b, "query", json!({"model": "site", "text": "hall"})).unwrap_err();
    assert!(e.contains("no text index"), "{e}");
    // Malformed arguments name the problem.
    let e = call(&s, "query", json!({"limit": 3})).unwrap_err();
    assert!(
        e.contains("bad arguments for `query`") && e.contains("missing field `model`"),
        "{e}"
    );
    let e = call(&s, "query", json!({"model": "site", "filter": {}})).unwrap_err();
    assert!(e.contains("unknown field `filter`"), "{e}");
}

#[test]
fn a_tier_excluded_field_is_refused_in_the_compilers_words() {
    let s = open(tiered());
    let want = format!(
        "denied: 'secret' is out of scope for this tier (nodegroup '{}' was excluded at emit)",
        ng(G_SITE, SECRET)
    );
    // Exact, guessed, in a facet and in `get`: the same refusal.
    let e = call(
        &s,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "secret", "value": HUSH}}}),
    )
    .unwrap_err();
    assert_eq!(e, want);
    let e = call(&s, "query", json!({"model": "site", "where": {"concept": {"path": {"guess": "secret"}, "value": HUSH}}})).unwrap_err();
    assert_eq!(e, want);
    let e = call(&s, "get", json!({"id": site(5), "fields": ["secret"]})).unwrap_err();
    assert_eq!(e, want);
    // It is not listed as a field, and the answer says a field is absent, no more.
    let v = ok(&s, "browse", json!({"model": "site"}));
    assert!(!v["fields"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["id"] == "secret"));
    assert!(v["out_of_scope"].as_str().unwrap().contains("1 field(s)"));
    // The record itself reads, without the field.
    let v = ok(&s, "get", json!({"id": site(5)}));
    assert!(v["record"].get("secret").is_none(), "{v}");
}

#[test]
fn browse_walks_fields_and_a_field_vocabulary() {
    let s = open(base());
    let v = ok(&s, "browse", json!({"model": {"guess": "site"}}));
    let fields = v["fields"].as_array().unwrap();
    let material = fields.iter().find(|f| f["id"] == "material").unwrap();
    assert_eq!(material["name"], "Material");
    assert_eq!(material["datatype"], "reference");
    assert_eq!(material["filter"], "concept");
    assert_eq!(material["class"], format!("{CRM}E57_Material"));
    assert_eq!(material["property"], format!("{CRM}P45_consists_of"));
    assert_eq!(
        material["vocabulary"],
        json!({"observed": 5, "declared": 7, "collection": C_MATERIALS})
    );
    let parish_f = fields.iter().find(|f| f["id"] == "parish").unwrap();
    assert_eq!(parish_f["filter"], "link");
    assert_eq!(
        parish_f["links_to"],
        json!([{"model": "Parish", "links": 3}])
    );
    assert_eq!(
        fields.iter().find(|f| f["id"] == "built").unwrap()["filter"],
        "range"
    );
    assert_eq!(
        fields.iter().find(|f| f["id"] == "label").unwrap()["filter"],
        "text"
    );

    // The top of the material vocabulary, most used first, with roll-up counts.
    let v = ok(&s, "browse", json!({"model": "site", "field": "material"}));
    let top = v["top"].as_array().unwrap();
    assert_eq!(
        top[0],
        json!({"id": METAL, "label": "metal", "records": 3, "narrower": 3, "in_scope": "declared+observed"})
    );
    assert_eq!(top[1]["id"], PLASTIC);
    assert_eq!(
        top[2],
        json!({"id": STONE, "label": "stone", "records": 0, "in_scope": "declared"})
    );
    // One level down.
    let v = ok(
        &s,
        "browse",
        json!({"model": "site", "field": "material", "concept": {"guess": "metal"}}),
    );
    assert_eq!(v["concept"]["records"], 3);
    let kids: Vec<&str> = v["narrower"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["label"].as_str().unwrap())
        .collect();
    assert_eq!(kids, ["gold", "silver", "bronze"]);
    // Paging.
    let v = ok(&s, "browse", json!({"model": "site", "limit": 2}));
    assert_eq!(v["fields"].as_array().unwrap().len(), 2);
    assert_eq!(v["more"], 5);
}

#[test]
fn get_reads_a_record_or_only_the_named_fields() {
    let s = open(base());
    let v = ok(&s, "get", json!({"id": site(1)}));
    assert_eq!(v["model"], "Site");
    assert_eq!(v["name"], "Gold Hall");
    let record = v["record"].to_string();
    assert!(
        record.contains("gold") && record.contains("1850"),
        "{record}"
    );
    // Only `built`: the material is not hydrated at all.
    let v = ok(
        &s,
        "get",
        json!({"id": site(1), "fields": [{"guess": "date built"}]}),
    );
    assert_eq!(v["fields"], json!(["built"]));
    let record = v["record"].to_string();
    assert!(
        record.contains("1850") && !record.contains("gold"),
        "{record}"
    );
    let e = call(&s, "get", json!({"id": "nope"})).unwrap_err();
    assert!(e.contains("no record with id 'nope'"), "{e}");
}

#[test]
fn without_a_vocabulary_scope_is_observed_only_and_terms_are_ids() {
    let s = open(bare());
    let v = ok(&s, "overview", json!({}));
    assert_eq!(v["vocabularies"]["concepts"], 0);
    assert!(
        v["source"]["vocabulary"]
            .as_str()
            .unwrap()
            .contains("none carried"),
        "{v}"
    );
    // An id still filters (the default operator falls back to `is`).
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "material", "value": GOLD_METAL}}}),
    );
    assert_eq!(ids(&v), [site(1)]);
    assert_eq!(v["resolved_as"]["where"]["concept"]["op"], "is");
    // A name cannot match an id: unmatched, with the field's observed ids offered.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": "gold"}}}}),
    );
    let sl = slot(&v, "where.concept.value");
    assert_eq!(sl["status"], "unmatched");
    assert_eq!(candidate_ids(sl), [METAL, GOLD_METAL, SILVER, GOLD_PLASTIC]);
    assert!(sl["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["in_scope"] == "observed" && c["records"] == 1));
}

/// A text condition restricted to a field the text index does not cover is
/// refused, saying which fields are searchable; and `browse` does not offer a
/// text filter on such a field in the first place.
#[test]
fn a_text_condition_on_an_unindexed_field_is_refused_naming_the_searchable_fields() {
    // The full head indexes every string field: `label` takes a text filter.
    let s = open(base());
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"text": {"query": "hall", "fields": ["label"]}}}),
    );
    assert!(v["count"].as_u64().unwrap() > 0, "{v}");
    assert!(v["source"].get("text_unindexed_fields").is_none(), "{v}");

    // This head's index covers the record names only.
    let s = open(names_only());
    let v = ok(&s, "browse", json!({"model": "site"}));
    let label = v["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "label")
        .unwrap()
        .clone();
    assert_eq!(
        label["filter"], "none",
        "an unindexed string field takes no text filter: {label}"
    );
    // Unrestricted text and the name descriptor still answer.
    let v = ok(&s, "query", json!({"model": "site", "text": "hall"}));
    assert!(v["count"].as_u64().unwrap() > 0, "{v}");
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"text": {"query": "hall", "fields": [{"descriptor": "name"}]}}}),
    );
    assert!(v["count"].as_u64().unwrap() > 0, "{v}");
    // Restricted to the unindexed field: an error, not "0 records".
    for w in [
        json!({"text": {"query": "hall", "fields": ["label"]}}),
        json!({"not": {"text": {"query": "hall", "fields": ["label"]}}}),
    ] {
        let e = call(&s, "query", json!({"model": "site", "where": w})).unwrap_err();
        assert!(
            e.contains("'label' is not in the text index of any layer"),
            "{e}"
        );
        assert!(
            e.contains(r#"Indexed: {"descriptor": "description"}, {"descriptor": "name"}."#),
            "{e}"
        );
    }
    // With an indexed field beside it: answered, the gap named in `source`.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"text": {"query": "hall", "fields": [{"descriptor": "name"}, "label"]}}}),
    );
    assert!(v["count"].as_u64().unwrap() > 0, "{v}");
    assert_eq!(
        v["source"]["text_unindexed_fields"],
        json!([{"layer": 0, "model": "Site", "field": "label"}]),
        "{v}"
    );
    assert!(
        v["source"]["text_fields_note"]
            .as_str()
            .unwrap()
            .contains("not exhaustive"),
        "{v}"
    );
}

/// Every answer that used text says which layers could not be searched. Here
/// the second layer (the tiered head) was emitted without a text index.
#[test]
fn a_text_answer_names_the_layers_without_a_text_index() {
    let (base, graphs) = base().clone();
    let s = Session::open(&Config {
        layers: vec![base, tiered().0.clone()],
        graphs: vec![graphs],
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
    .expect("open");
    let v = ok(&s, "query", json!({"model": "site", "text": "forge"}));
    assert_eq!(v["source"]["layers"].as_array().unwrap().len(), 2);
    let gaps = v["source"]["text_unindexed"]
        .as_array()
        .expect("gaps listed");
    assert!(
        gaps.iter().any(|g| g["layer"] == 1 && g["model"] == "Site"),
        "{v}"
    );
    assert!(v["source"]["text_note"]
        .as_str()
        .unwrap()
        .contains("not exhaustive"));
    // A query that used no text does not carry the gap list.
    let v = ok(&s, "query", json!({"model": "site", "count_only": true}));
    assert!(v["source"].get("text_unindexed").is_none());
}

/// A concept in two collections: what the resolver shows. `gold` the metal is
/// also listed in Colours, under `yellow`.
///
/// Both of its parent chains are shown, and its records count under BOTH
/// parents: a roll-up count is the number of records carrying the term or
/// anything narrower, and gold is narrower than each. (This used to be wrong:
/// the layered catalogue view kept one of the concept's two intervals, so its
/// records rolled up to one parent only, and which one was not defined.)
///
/// Every count shown is checked against the query it advertises:
/// `descendant_or_self_of` that term on that field.
#[test]
fn a_concept_in_two_collections_shows_both_parents_and_rolls_up_to_both() {
    let head = emit_with("shared", None, Some(shared_vocabulary()), false);
    let s = open(&head);
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": "gold"}}}}),
    );
    let sl = slot(&v, "where.concept.value");
    let metal = sl["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == GOLD_METAL)
        .unwrap();
    let mut chains = vec![metal["path"].as_str().unwrap().to_string()];
    chains.extend(
        metal["also_under"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c.as_str().unwrap().to_string()),
    );
    chains.sort();
    assert_eq!(
        chains,
        ["Colours > yellow > gold", "Materials > metal > gold"]
    );
    assert_eq!(metal["records"], 1, "the concept's own count");

    // What the query engine says each term matches on `material`.
    let matched = |id: &str| -> u64 {
        let v = ok(
            &s,
            "query",
            json!({"model": "site", "count_only": true,
                   "where": {"concept": {"path": "material", "value": id, "op": "descendant_or_self_of"}}}),
        );
        v["count"]
            .as_u64()
            .unwrap_or_else(|| panic!("no count for {id}: {v}"))
    };
    // Site 1 is gold, site 3 silver, site 4 metal itself: metal is 3. Gold is
    // also narrower than yellow, so site 1 counts there too.
    assert_eq!(matched(METAL), 3);
    assert_eq!(matched(YELLOW), 1);
    assert_eq!(matched(GOLD_METAL), 1);

    // `browse` of the field: the top terms and their roll-up counts.
    let v = ok(&s, "browse", json!({"model": "site", "field": "material"}));
    let count = |list: &Value, id: &str| -> Option<u64> {
        list.as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .map(|c| c["records"].as_u64().unwrap())
    };
    assert_eq!(count(&v["top"], METAL), Some(3), "{v}");
    assert_eq!(count(&v["top"], YELLOW), Some(1), "{v}");
    for c in v["top"].as_array().unwrap() {
        let id = c["id"].as_str().unwrap();
        assert_eq!(
            c["records"].as_u64().unwrap(),
            matched(id),
            "top term {id}: {v}"
        );
    }
    // Beneath each parent: gold, with its one record.
    for parent in [METAL, YELLOW] {
        let v = ok(
            &s,
            "browse",
            json!({"model": "site", "field": "material", "concept": parent}),
        );
        assert_eq!(
            v["concept"]["records"].as_u64().unwrap(),
            matched(parent),
            "{v}"
        );
        assert_eq!(
            count(&v["narrower"], GOLD_METAL),
            Some(1),
            "gold beneath {parent}: {v}"
        );
        for c in v["narrower"].as_array().unwrap() {
            let id = c["id"].as_str().unwrap();
            assert_eq!(
                c["records"].as_u64().unwrap(),
                matched(id),
                "term {id} beneath {parent}: {v}"
            );
        }
    }
}

/// "Nearest broader" for a shared concept goes up EVERY chain. `stone` is a
/// top-level material that no record uses; here it is also listed in Colours,
/// under `red`. A query for stone on the colour field is empty, and the nearest
/// broader term with records is red (site 1's finish) — reachable only through
/// stone's second position. (When the layered view kept one interval per
/// concept, which of the two survived was undefined, so this held or not by
/// chance; on the fixture as it stands it happened to hold.)
#[test]
fn the_nearest_broader_term_of_a_shared_concept_is_found_through_either_collection() {
    let mut vocab = vocabulary();
    vocab[1]["concepts"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id": STONE, "prefLabel": {"en": "stone"}, "broader": [RED]}));
    let head = emit_with("shared-broader", None, Some(vocab), false);
    let s = open(&head);
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "finish", "value": STONE}}}),
    );
    assert_eq!(v["count"], 0, "{v}");
    let c = v["empty"]["conditions"].as_array().unwrap();
    assert_eq!(c[0]["count"], 0);
    assert_eq!(
        c[0]["broader"],
        json!({"id": RED, "label": "red", "records": 1}),
        "{v}"
    );
    // And red's own roll-up is what the query for red returns.
    let n = ok(
        &s,
        "query",
        json!({"model": "site", "count_only": true, "where": {"concept": {"path": "finish", "value": RED}}}),
    );
    assert_eq!(n["count"], 1);
    // On `material`, stone has no broader term with records: its Materials
    // position is top-level, and red has no record on this field.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "material", "value": STONE}}}),
    );
    assert_eq!(v["count"], 0);
    let c = v["empty"]["conditions"].as_array().unwrap();
    assert!(c[0].get("broader").is_none(), "{v}");
}

/// Blind-test finding 1. A list of alternatives resolves through one name; the
/// answer says which, which of the others match nothing, and which would on
/// their own have meant a different term.
#[test]
fn a_list_of_alternatives_says_which_name_was_used_and_what_became_of_the_rest() {
    let s = open(base());
    let material = |guess: Value| json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": guess}}}});
    // The first name matches nothing; the second is the answer.
    let v = ok(&s, "query", material(json!(["zirconium", "silver"])));
    assert_eq!(ids(&v), [site(3)], "{v}");
    let slot = &v["resolved_as"]["slots"][0];
    assert_eq!(slot["id"], SILVER);
    assert_eq!(slot["used"], "silver");
    assert_eq!(slot["no_match"], json!(["zirconium"]));
    assert!(slot.get("other_match").is_none(), "{slot}");
    // A name that alone would have resolved to a DIFFERENT term is shown with
    // that term, not swallowed; one that reaches the same term is not listed.
    let v = ok(
        &s,
        "query",
        material(json!(["argentum", "silver", "white metal"])),
    );
    let slot = &v["resolved_as"]["slots"][0];
    assert_eq!(slot["id"], SILVER);
    assert_eq!(slot["used"], "silver");
    assert!(slot.get("no_match").is_none(), "{slot}");
    let other = slot["other_match"].as_array().unwrap();
    assert_eq!(other.len(), 1, "{slot}");
    assert_eq!(other[0]["guess"], "white metal");
    assert_eq!(other[0]["id"], METAL);
    assert_eq!(other[0]["path"], "Materials > metal");
    // A name that alone is ambiguous says so, with what it tied between.
    let v = ok(&s, "query", material(json!(["silver", "gold leaf"])));
    let slot = &v["resolved_as"]["slots"][0];
    assert_eq!(
        (&slot["id"], &slot["used"]),
        (&json!(SILVER), &json!("silver"))
    );
    let tied: Vec<&Value> = slot["other_match"][0]["ambiguous"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| &c["id"])
        .collect();
    assert_eq!(slot["other_match"][0]["guess"], "gold leaf");
    assert_eq!(tied, [GOLD_METAL, GOLD_PLASTIC]);
    // One name: nothing added.
    let v = ok(&s, "query", material(json!("silver")));
    let slot = &v["resolved_as"]["slots"][0];
    assert!(
        slot.get("used").is_none() && slot.get("no_match").is_none(),
        "{slot}"
    );
    // Model and field slots say the same.
    let v = ok(
        &s,
        "query",
        json!({"model": {"guess": ["qqqq", "site"]},
               "where": {"concept": {"path": {"guess": ["xyzzy", "surface colour"]}, "value": RED}}}),
    );
    let slots = v["resolved_as"]["slots"]
        .as_array()
        .unwrap_or_else(|| panic!("{v}"));
    let model = slots.iter().find(|x| x["slot"] == "model").unwrap();
    assert_eq!(
        (&model["used"], &model["no_match"]),
        (&json!("site"), &json!(["qqqq"])),
        "{model}"
    );
    let field = slots
        .iter()
        .find(|x| x["slot"] == "where.concept.path")
        .unwrap();
    assert_eq!(field["id"], "finish");
    assert_eq!(
        (&field["used"], &field["no_match"]),
        (&json!("surface colour"), &json!(["xyzzy"])),
        "{field}"
    );
}

/// Blind-test finding 3. A concept facet rolls up by default; `rollup: false`
/// counts each record under exactly the term it carries. Either way the facet
/// says which.
#[test]
fn a_concept_facet_counts_own_values_when_asked_and_says_which_it_did() {
    let s = open(base());
    let facet = |s: &Session, spec: Value| {
        ok(
            s,
            "query",
            json!({"model": "site", "count_only": true, "facets": [{"concept": spec}]}),
        )["facets"][0]
            .clone()
    };
    let count = |f: &Value, id: &str| {
        f["buckets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["id"] == id)
            .map(|b| b["count"].clone())
    };
    let f = facet(&s, json!({"field": "material"}));
    assert!(f["counts"].as_str().unwrap().starts_with("rollup:"), "{f}");
    assert_eq!(count(&f, METAL), Some(json!(3)));
    let f = facet(&s, json!({"field": "material", "rollup": false}));
    assert!(f["counts"].as_str().unwrap().starts_with("own:"), "{f}");
    // Old Forge alone carries `metal` itself; the collection is no bucket.
    assert_eq!(count(&f, METAL), Some(json!(1)));
    assert_eq!(count(&f, GOLD_METAL), Some(json!(1)));
    assert_eq!(count(&f, SILVER), Some(json!(1)));
    assert_eq!(count(&f, GOLD_PLASTIC), Some(json!(1)));
    assert_eq!(f["buckets"].as_array().unwrap().len(), 4, "{f}");
    assert_eq!(f["missing"], 1);
    // No hierarchy in the layers: own values whatever was asked, and it says so.
    let b = open(bare());
    let f = facet(&b, json!({"field": "material", "rollup": true}));
    assert!(f["counts"].as_str().unwrap().starts_with("own:"), "{f}");
    assert!(
        f["counts"].as_str().unwrap().contains("no hierarchy"),
        "{f}"
    );
    assert_eq!(count(&f, METAL), Some(json!(1)));
    // The tool description tells the caller the switch exists.
    let tools = ros_madair_mcp::tools::tool_list(true).to_string();
    assert!(
        tools.contains("rollup false counts it under exactly the term it carries"),
        "{tools}"
    );
}

/// Blind-test finding 4. `get` returns only the fields asked for (their
/// nodegroup holds others), takes the id bare, and shows a linked record as
/// id and name: from the tiles' title cache, or looked up when there is none.
#[test]
fn get_returns_only_the_fields_asked_for_takes_a_bare_id_and_names_linked_records() {
    let s = open(plain());
    // Everything: three fields of one nodegroup, links named (no title cache
    // in this head, so the names are looked up); a target with no name keeps
    // its id alone.
    let v = ok(&s, "get", json!({"id": building(1)}));
    let profile = &v["record"]["profile"];
    assert_eq!(profile["role"], "Depot", "{v}");
    assert_eq!(profile["floors"], 2, "{v}");
    assert_eq!(
        profile["keyholder"],
        json!([{"id": building(2), "name": "Gate Lodge"}, {"id": building(3)}]),
        "{v}"
    );
    // Two of the three: `floors` shares their nodegroup and is not returned.
    let v = ok(
        &s,
        "get",
        json!({"id": building(1), "fields": ["role", {"guess": "key holder"}]}),
    );
    assert_eq!(v["fields"], json!(["role", "keyholder"]));
    assert_eq!(
        v["record"],
        json!({"profile": {"role": "Depot", "keyholder": [{"id": building(2), "name": "Gate Lodge"}, {"id": building(3)}]}}),
        "{v}"
    );
    let v = ok(&s, "get", json!({"id": building(1), "fields": ["floors"]}));
    assert_eq!(v["record"], json!({"profile": {"floors": 2}}), "{v}");
    // The id bare, as a result row, and as a URL ending in it.
    for args in [
        json!(building(2)),
        json!({"id": {"id": building(2), "name": "Gate Lodge"}}),
        json!({"id": format!("https://example.org/resources/{}", building(2))}),
        json!({"id": format!(" {} ", building(2))}),
    ] {
        let v = ok(&s, "get", args.clone());
        assert_eq!(v["id"], building(2), "{args}");
        assert_eq!(v["name"], "Gate Lodge", "{args}");
    }
    // Over the protocol too: `arguments` may be the id string for `get` only.
    let line = |tool: &str, args: Value| {
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}}).to_string()
    };
    let reply =
        ros_madair_mcp::protocol::handle_line(&s, &line("get", json!(building(2)))).unwrap();
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    assert!(
        reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Gate Lodge"),
        "{reply}"
    );
    let reply = ros_madair_mcp::protocol::handle_line(&s, &line("overview", json!("x"))).unwrap();
    assert_eq!(reply["error"]["code"], -32602, "{reply}");
    // With a title cache (the fixture head) the link has both id and name, where
    // hydration alone gives the name only.
    let b = open(base());
    let v = ok(&b, "get", json!({"id": site(1), "fields": ["parish"]}));
    assert_eq!(
        v["record"]["parish_group"][0]["parish"],
        json!({"id": parish(1), "name": "Ardmore"}),
        "{v}"
    );
}

/// Blind-test finding 2. Candidates of a choice where one is a broader term of
/// another say so on both, and the slot says what choosing the broader means.
#[test]
fn a_choice_between_a_term_and_its_narrower_term_says_one_contains_the_other() {
    let s = open(base());
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": ["metal", "silver"]}}}}),
    );
    let sl = slot(&v, "where.concept.value");
    assert_eq!(sl["status"], "ambiguous");
    let cand = |id: &str| {
        sl["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(cand(METAL)["contains"], json!([SILVER]));
    assert!(cand(METAL).get("within").is_none());
    assert_eq!(cand(SILVER)["within"], json!([METAL]));
    assert!(cand(SILVER).get("contains").is_none());
    assert!(
        sl["note"]
            .as_str()
            .unwrap()
            .contains("choosing a broader one also matches the records of the narrower ones"),
        "{sl}"
    );
    // Siblings: neither contains the other, and nothing is said.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": ["silver", "bronze"]}}}}),
    );
    let sl = slot(&v, "where.concept.value");
    assert!(
        sl["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c.get("contains").is_none() && c.get("within").is_none()),
        "{sl}"
    );
    assert!(!sl["note"].as_str().unwrap().contains("broader"), "{sl}");
}

/// Blind-test finding 7. Ontology terms are suggested only when some model or
/// field carries one.
#[test]
fn ontology_slots_are_suggested_only_when_the_models_carry_ontology_terms() {
    use ros_madair_mcp::tools::{instructions, tool_list};
    let with = open(base());
    assert!(with.has_ontology());
    let text = instructions(with.has_ontology());
    assert!(text.contains("Use standard ontology terms"), "{text}");
    let tools = tool_list(with.has_ontology()).to_string();
    assert!(
        tools.contains("domain_class") && tools.contains("ontology classes"),
        "{tools}"
    );
    assert!(ok(&with, "overview", json!({})).get("ontology").is_none());

    let without = open(plain());
    assert!(!without.has_ontology());
    let text = instructions(without.has_ontology());
    assert!(
        !text.contains("Use standard ontology terms") && !text.contains("CIDOC"),
        "{text}"
    );
    assert!(
        text.contains("carry no ontology classes or properties"),
        "{text}"
    );
    let tools = tool_list(without.has_ontology()).to_string();
    for word in [
        "domain_class",
        "\"property\"",
        "\"class\"",
        "ontology",
        "P45",
        "E53",
    ] {
        assert!(!tools.contains(word), "{word} in {tools}");
    }
    let v = ok(&without, "overview", json!({}));
    assert!(v["ontology"].as_str().unwrap().starts_with("none"), "{v}");
    // The server says the same over the protocol.
    let init = ros_madair_mcp::protocol::handle_line(
        &without,
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{}}}"#,
    )
    .unwrap();
    assert!(
        init["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("carry no ontology"),
        "{init}"
    );
    // A guess still works by name, and one sent anyway with a class is told why it fails.
    let v = ok(&without, "query", json!({"model": {"guess": "buildings"}}));
    assert_eq!(v["count"], 3, "{v}");
    let v = ok(
        &without,
        "query",
        json!({"model": {"guess": "buildings", "class": "E22"}}),
    );
    assert_eq!(slot(&v, "model.class")["status"], "unmatched", "{v}");
}

/// Sites whose `built` (a `date` field) holds three plain dates and two EDTF
/// values a date field does not read.
fn dated() -> &'static (std::path::PathBuf, std::path::PathBuf) {
    static HEAD: std::sync::OnceLock<(std::path::PathBuf, std::path::PathBuf)> =
        std::sync::OnceLock::new();
    HEAD.get_or_init(|| {
        let res = |n: u8, name: &str, built: &str| {
            let id = site(n);
            let tile = |field: u8, value: Value| {
                json!({"tileid": format!("{field}0{}", &id[2..]), "nodegroup_id": ng(G_SITE, field), "parenttile_id": null,
                       "resourceinstance_id": id, "sortorder": 0, "provisionaledits": null, "data": {nid(G_SITE, field): value}})
            };
            json!({"resourceinstance": {"resourceinstanceid": id, "graph_id": G_SITE, "name": name, "legacyid": null,
                    "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}},
                   "tiles": [tile(0, json!({"en": {"value": name, "direction": "ltr"}})), tile(BUILT, json!(built))]})
        };
        emit_docs(
            "dated",
            graph_docs(),
            vec![("site", vec![
                res(1, "Year", "0812"),
                res(2, "March", "0812-03"),
                res(3, "June day", "0812-06-15"),
                res(4, "Perhaps", "0812?"),
                res(5, "Span", "0700/0750"),
            ])],
            None,
            None,
            false,
            true,
        )
    })
}

#[test]
fn date_conditions_overlap_and_say_what_is_not_indexed() {
    let s = open(dated());
    // overview: the field, the counts, and why.
    let v = ok(&s, "overview", json!({}));
    let site_model = v["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == G_SITE)
        .unwrap();
    assert_eq!(
        site_model["dates_not_indexed"],
        json!([{
            "field": "built", "values": 5, "not_indexed": 2,
            "note": "2 of 5 dated values are not indexed: a date field reads YYYY, YYYY-MM or YYYY-MM-DD only",
            "examples": ["0700/0750", "0812?"],
        }])
    );
    assert!(v["models"]
        .as_array()
        .unwrap()
        .iter()
        .all(|m| m["id"] == G_SITE || m.get("dates_not_indexed").is_none()));

    let sorted = |v: &Value| {
        let mut i = ids(v);
        i.sort();
        i
    };
    // A range is an overlap: the record dated only "0812" matches March to June.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"range": {"path": "built", "from": "0812-03", "to": "0812-06"}}}),
    );
    assert_eq!(sorted(&v), [site(1), site(2), site(3)]);
    let notes = v["notes"]
        .as_array()
        .expect("a note about the unindexed values");
    assert_eq!(notes.len(), 1, "{notes:?}");
    let note = notes[0].as_str().unwrap();
    assert!(
        note.starts_with("'built' (Site): 2 of 5 values of this field are not indexed"),
        "{note}"
    );
    assert!(
        note.contains("a date field reads YYYY, YYYY-MM or YYYY-MM-DD only"),
        "{note}"
    );
    // "in": one value for both ends. March does not match June.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"range": {"path": "built", "in": "0812-06"}}}),
    );
    assert_eq!(sorted(&v), [site(1), site(3)]);
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"range": {"path": "built", "in": "0812"}}}),
    );
    assert_eq!(v["count"], 3);
    // "to" alone reaches the END of the value given.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"range": {"path": "built", "to": "0812-03"}}}),
    );
    assert_eq!(sorted(&v), [site(1), site(2)]);
    // before / after: the whole value.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"before": {"path": "built", "value": "0812-06"}}}),
    );
    assert_eq!(sorted(&v), [site(2)]);
    assert_eq!(v["notes"].as_array().map(|n| n.len()), Some(1));
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"after": {"path": {"guess": "date built"}, "value": "0812-03"}}}),
    );
    assert_eq!(sorted(&v), [site(3)]);
    // Two conditions on the field: the note is given once.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"all": [
        {"after": {"path": "built", "value": "0811"}}, {"before": {"path": "built", "value": "0813"}}]}}),
    );
    assert_eq!(v["count"], 3);
    assert_eq!(v["notes"].as_array().map(|n| n.len()), Some(1));
    // A facet: a record counts in every range it overlaps, and the answer says so.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "count_only": true,
        "facets": [{"ordered": {"field": "built", "boundaries": ["0812-01", "0812-07"]}}]}),
    );
    let f = &v["facets"][0];
    let counts: Vec<u64> = f["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["count"].as_u64().unwrap())
        .collect();
    assert_eq!(counts, [0, 3, 1]);
    assert_eq!(
        f["spans"],
        "a dated value counts in every bucket it overlaps"
    );
    assert_eq!(f["missing"], 2);
    assert_eq!(v["notes"].as_array().map(|n| n.len()), Some(1));
    // What cannot be read is refused as an endpoint, in the same words as ever.
    let e = call(
        &s,
        "query",
        json!({"model": "site", "where": {"range": {"path": "built", "from": "0812?"}}}),
    )
    .unwrap_err();
    assert!(
        e.contains("'0812?' is not a valid value for 'built'"),
        "{e}"
    );
    let e = call(
        &s,
        "query",
        json!({"model": "site", "where": {"range": {"path": "built", "in": "0812", "to": "0813"}}}),
    )
    .unwrap_err();
    assert!(e.contains("\"in\" stands for both ends"), "{e}");

    // A head whose dates are all readable: no note, nothing in overview.
    let s = open(base());
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"range": {"path": "built", "in": "1850"}}}),
    );
    assert_eq!(ids(&v), [site(1)]);
    assert!(v.get("notes").is_none(), "{v}");
    let v = ok(&s, "overview", json!({}));
    assert!(v["models"]
        .as_array()
        .unwrap()
        .iter()
        .all(|m| m.get("dates_not_indexed").is_none()));
}

/// The same model with `built` as an `edtf` field: qualified, open-ended and
/// interval values are indexed, a set is not.
fn dated_edtf() -> &'static (std::path::PathBuf, std::path::PathBuf) {
    static HEAD: std::sync::OnceLock<(std::path::PathBuf, std::path::PathBuf)> =
        std::sync::OnceLock::new();
    HEAD.get_or_init(|| {
        let mut graphs = graph_docs();
        for (_, doc) in graphs.iter_mut() {
            for node in doc["graph"][0]["nodes"].as_array_mut().unwrap() {
                if node["alias"] == "built" {
                    node["datatype"] = json!("edtf");
                }
            }
        }
        let res = |n: u8, name: &str, built: &str| {
            let id = site(n);
            let tile = |field: u8, value: Value| {
                json!({"tileid": format!("{field}0{}", &id[2..]), "nodegroup_id": ng(G_SITE, field), "parenttile_id": null,
                       "resourceinstance_id": id, "sortorder": 0, "provisionaledits": null, "data": {nid(G_SITE, field): value}})
            };
            json!({"resourceinstance": {"resourceinstanceid": id, "graph_id": G_SITE, "name": name, "legacyid": null,
                    "descriptors": {"en": {"name": name, "description": "", "map_popup": ""}}},
                   "tiles": [tile(0, json!({"en": {"value": name, "direction": "ltr"}})), tile(BUILT, json!(built))]})
        };
        emit_docs(
            "dated-edtf",
            graphs,
            vec![("site", vec![
                res(1, "Year", "0812"),
                res(2, "About then", "0812~"),
                res(3, "Perhaps March", "0812-03?"),
                res(4, "By 700", "../0700"),
                res(5, "One of", "[0812,0813]"),
                res(6, "A reign", "0800/0820"),
            ])],
            None,
            None,
            false,
            true,
        )
    })
}

#[test]
fn edtf_dates_match_as_intervals_and_say_when_they_are_qualified() {
    let s = open(dated_edtf());
    let v = ok(&s, "overview", json!({}));
    let site_model = v["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == G_SITE)
        .unwrap();
    assert_eq!(
        site_model["dates_not_indexed"],
        json!([{
            "field": "built", "values": 6, "not_indexed": 1,
            "note": "1 of 6 dated values are not indexed: EDTF sets, seasons 25 to 41, long (Y) years, qualifiers inside a date and malformed values are not readable",
            "examples": ["[0812,0813]"],
        }])
    );
    let by_id = |v: &Value| -> std::collections::BTreeMap<String, Value> {
        v["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| (r["id"].as_str().unwrap().to_string(), r.clone()))
            .collect()
    };
    // In 812: the year, the approximate year, the uncertain month, the interval.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"range": {"path": "built", "in": "0812"}}}),
    );
    let got = by_id(&v);
    assert_eq!(
        got.keys().cloned().collect::<Vec<_>>(),
        [site(1), site(2), site(3), site(6)]
    );
    // Each qualified result says so; the others say nothing.
    assert_eq!(
        got[&site(2)]["qualified"],
        json!({"built": ["approximate"]})
    );
    assert_eq!(got[&site(3)]["qualified"], json!({"built": ["uncertain"]}));
    assert!(
        got[&site(1)].get("qualified").is_none() && got[&site(6)].get("qualified").is_none(),
        "{v}"
    );
    let notes: Vec<&str> = v["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().unwrap())
        .collect();
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(
        notes[0].starts_with(
            "'built' (Site): 1 values of this field are marked approximate and 1 uncertain"
        ),
        "{}",
        notes[0]
    );
    assert!(
        notes[1].starts_with("'built' (Site): 1 of 6 values of this field are not indexed"),
        "{}",
        notes[1]
    );
    // An open start matches anything early enough; an interval anywhere inside it.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"range": {"path": "built", "to": "0650"}}}),
    );
    assert_eq!(ids(&v), [site(4)]);
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"range": {"path": "built", "in": "0805"}}}),
    );
    assert_eq!(ids(&v), [site(6)]);
    // An endpoint may itself be an interval or open-ended on an edtf field.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"range": {"path": "built", "in": "0600/0750"}}}),
    );
    assert_eq!(ids(&v), [site(4)]);
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "count_only": true, "where": {"range": {"path": "built", "in": "../0811"}}}),
    );
    assert_eq!(v["count"], 2, "the open start and the interval from 800");
    // before / after: an open start is never 'after'; the interval is not before 812.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"before": {"path": "built", "value": "0812"}}}),
    );
    assert_eq!(ids(&v), [site(4)]);
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "count_only": true, "where": {"after": {"path": "built", "value": "0700"}}}),
    );
    assert_eq!(v["count"], 4);
    // The facet places the open start in the first bucket and the interval in three.
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "count_only": true,
        "facets": [{"ordered": {"field": "built", "boundaries": ["0800", "0812", "0813"]}}]}),
    );
    let f = &v["facets"][0];
    let counts: Vec<u64> = f["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["count"].as_u64().unwrap())
        .collect();
    assert_eq!(counts, [1, 1, 4, 1]);
    assert_eq!(f["missing"], 1);
}

/// A model some layer's tier excludes is refused by name wherever it is
/// addressed, also when a full head under the tiered one holds its records.
#[test]
fn a_tier_excluded_model_is_refused_by_name_in_a_stack() {
    let (base, graphs) = base().clone();
    let cut = emit(
        "xmodel",
        Some(ros_madair_emit::TierFilter {
            name: "no-people".into(),
            exclude_models: std::collections::HashSet::from([G_PERSON.to_string()]),
            ..Default::default()
        }),
        true,
        false,
    );
    let s = Session::open(&Config {
        layers: vec![base, cut.0.clone()],
        graphs: vec![graphs],
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
    .expect("open");
    let want = format!("denied: model '{G_PERSON}' is out of scope for this tier (excluded model)");
    for (tool, args) in [
        ("query", json!({"model": "person"})),
        ("query", json!({"model": "person", "count_only": true})),
        ("query", json!({"model": {"guess": "person"}})),
        ("query", json!({"model": "person", "text": "anyone"})),
        ("browse", json!({"model": "person"})),
        ("get", json!({"id": person(1)})),
        ("find", json!({"name": "anyone", "model": "person"})),
    ] {
        let e = match call(&s, tool, args.clone()) {
            Err(e) => e,
            Ok(v) => panic!("{tool} {args}: answered {v}"),
        };
        assert!(e.contains(&want), "{tool} {args}: {e}");
    }
    // The overview does not describe it, and what is kept still answers.
    let v = ok(&s, "overview", json!({}));
    let names: Vec<&str> = v["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Site", "Parish"], "{v}");
    assert!(!v["relationships"].to_string().contains("Person"), "{v}");
    assert_eq!(v["source"]["excluded_models"], json!([G_PERSON]));
    let v = ok(&s, "query", json!({"model": "site", "count_only": true}));
    assert_eq!(v["count"], 5, "{v}");
    // By name the excluded model's record is not found, though the lower layer
    // holds it under that name; `scene` refuses it by id in the same words and
    // does not list it among what links to the parish.
    let v = ok(&s, "find", json!({"name": "Áine"}));
    assert_eq!(v["status"], "unmatched", "{v}");
    let v = ok(&s, "scene", json!({"about": [person(1), parish(1)]}));
    assert_eq!(
        v["unresolved"],
        json!([{"about": person(1), "status": "denied", "reason": want}]),
        "{v}"
    );
    assert_eq!(v["entities"][0]["id"], parish(1), "{v}");
    let text = v["entities"].to_string();
    assert!(
        !text.contains("Áine") && !text.contains(&person(1)) && !text.contains("lives_in"),
        "{v}"
    );
}

/// The overview's `source` says which nodegroups more than one layer writes
/// for the same resource, when any does (here both layers hold every record).
#[test]
fn the_overview_reports_nodegroups_with_more_than_one_writer() {
    let (base, graphs) = base().clone();
    let s = Session::open(&Config {
        layers: vec![base, tiered().0.clone()],
        graphs: vec![graphs],
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
    .expect("open");
    let v = ok(&s, "overview", json!({}));
    let report = &v["source"]["multi_writer"];
    // Compact: a count, the layers, and per model how many groups and records;
    // no per-nodegroup ids.
    assert!(report["field_groups"].as_u64().unwrap() >= 2, "{v}");
    assert_eq!(report["layers"], json!([0, 1]));
    assert!(
        report["models"]["Site"]["field_groups"].as_u64().unwrap() >= 1,
        "{v}"
    );
    assert_eq!(report["models"]["Site"]["records"], 5, "{v}");
    assert!(report["means"].as_str().unwrap().contains("replaces"));
    assert!(
        !report.to_string().contains(&ng(G_SITE, MATERIAL)),
        "{report}"
    );
    assert!(
        report.to_string().len() < 700,
        "a caller can read it: {report}"
    );
    // A single head has nothing to report, and other answers do not carry it.
    let one = open(fixture::base());
    assert!(ok(&one, "overview", json!({}))["source"]
        .get("multi_writer")
        .is_none());
    let v = ok(&s, "query", json!({"model": "site", "count_only": true}));
    assert!(v["source"].get("multi_writer").is_none());
}

/// Blind re-run, game set: a tier stacked on its full head showed every record
/// and every link twice in `overview` (the per-layer summaries added up). The
/// counts are of the COMPOSED records, the ones `query` counts.
#[test]
fn the_overview_of_a_stack_counts_each_record_and_link_once() {
    let (base, graphs) = base().clone();
    let one = open(fixture::base());
    let stack = Session::open(&Config {
        layers: vec![base, tiered().0.clone()],
        graphs: vec![graphs],
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
    .expect("open");
    let (single, stacked) = (
        ok(&one, "overview", json!({})),
        ok(&stack, "overview", json!({})),
    );
    let records = |v: &Value, name: &str| {
        v["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == name)
            .unwrap()["records"]
            .clone()
    };
    for name in ["Site", "Parish", "Person"] {
        assert_eq!(
            records(&stacked, name),
            records(&single, name),
            "{name}: {stacked}"
        );
        let q = ok(
            &stack,
            "query",
            json!({"model": name.to_lowercase(), "count_only": true}),
        );
        assert_eq!(
            records(&stacked, name),
            q["count"],
            "overview and query agree on {name}"
        );
    }
    let links = |v: &Value| {
        let mut l: Vec<(String, String, u64)> = v["relationships"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["field"].as_str().unwrap().to_string(),
                    r["to"].as_str().unwrap().to_string(),
                    r["links"].as_u64().unwrap(),
                )
            })
            .collect();
        l.sort();
        l
    };
    assert_eq!(links(&stacked), links(&single), "{stacked}");
    assert!(
        links(&stacked).contains(&("parish".into(), "Parish".into(), 3)),
        "{stacked}"
    );
    assert!(
        stacked["counts"].as_str().unwrap().contains("counted once"),
        "{stacked}"
    );
    assert!(
        single.get("counts").is_none(),
        "a single head needs no such note"
    );
    // The field the tier cut has no row, although the full layer holds its values.
    assert!(
        !stacked["relationships"].to_string().contains("secret"),
        "{stacked}"
    );
}

/// Blind re-run M10: "the five most common materials" where hundreds of terms
/// tie. A cut that falls between equal counts says so, with how many values
/// share the count, and the order is stated; a list that is not cut, or cut
/// between different counts, says nothing of the kind.
#[test]
fn a_facet_cut_inside_a_tie_says_how_many_values_share_the_count() {
    let s = open(base());
    let facet = |spec: Value| {
        ok(
            &s,
            "query",
            json!({"model": "site", "count_only": true, "facets": [{"concept": spec}]}),
        )["facets"][0]
            .clone()
    };
    // Own values: gold (metal), silver, gold (plastic) and metal, one record each.
    let f = facet(json!({"field": "material", "rollup": false, "limit": 2}));
    assert_eq!(
        f["buckets"].as_array().unwrap().len(),
        2,
        "the limit holds: {f}"
    );
    assert_eq!(f["more"], 2, "{f}");
    assert_eq!(
        f["order"], "count, largest first; equal counts by id",
        "{f}"
    );
    let tie = &f["tie_at_limit"];
    assert_eq!(
        (&tie["count"], &tie["tied"], &tie["shown"], &tie["distinct"]),
        (&json!(1), &json!(4), &json!(2), &json!(4)),
        "{f}"
    );
    assert!(
        tie["note"].as_str().unwrap().contains("no value has more"),
        "{f}"
    );
    // Everything listed: no cut, so no tie to speak of and no order note.
    let f = facet(json!({"field": "material", "rollup": false}));
    assert!(
        f.get("tie_at_limit").is_none() && f.get("order").is_none() && f.get("more").is_none(),
        "{f}"
    );
    // Rolled up, `metal` (3 records) leads alone: a cut after it is between
    // different counts, so it is a real "top one".
    let f = facet(json!({"field": "material", "limit": 1}));
    assert_eq!(f["buckets"][0]["id"], METAL, "{f}");
    assert!(f.get("tie_at_limit").is_none(), "{f}");
    assert!(
        f["more"].as_u64().unwrap() > 0 && f.get("order").is_some(),
        "{f}"
    );
    // The tool description says what the key means.
    let tools = ros_madair_mcp::tools::tool_list(true).to_string();
    assert!(
        tools.contains("tie_at_limit") && tools.contains("largest count first"),
        "{tools}"
    );
}

/// Blind re-run M9: "red" resolved exactly to the leaf (2 records) and nothing
/// said that its family held 119. A resolved term gives its immediate broader
/// term with THAT term's rolled-up count, and says when it has narrower terms
/// or no records.
#[test]
fn a_resolved_term_gives_its_broader_term_with_that_terms_count() {
    let s = open(base());
    let slot = |value: Value| {
        let v = ok(
            &s,
            "query",
            json!({"model": "site", "count_only": true, "where": {"concept": {"path": "material", "value": value}}}),
        );
        v["resolved_as"]["slots"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["slot"] == "where.concept.value")
            .unwrap_or_else(|| panic!("{v}"))
            .clone()
    };
    // A leaf under `metal`: one record of its own, three in the family.
    let silver = slot(json!({"guess": "silver"}));
    assert_eq!(
        (&silver["id"], &silver["records"]),
        (&json!(SILVER), &json!(1)),
        "{silver}"
    );
    assert_eq!(
        silver["broader"],
        json!({"id": METAL, "label": "metal", "records": 3}),
        "{silver}"
    );
    assert!(
        silver.get("narrower").is_none() && silver.get("no_records").is_none(),
        "{silver}"
    );
    // A term with narrower terms says how many; a top term has no broader one.
    let metal = slot(json!({"guess": "metal"}));
    assert_eq!(metal["narrower"], 3, "{metal}");
    assert!(
        metal.get("broader").is_none(),
        "a collection is not a broader term: {metal}"
    );
    // A term no record carries says so beside its broader term.
    let bronze = slot(json!({"guess": "bronze"}));
    assert_eq!(bronze["records"], 0, "{bronze}");
    assert!(
        bronze["no_records"]
            .as_str()
            .unwrap()
            .contains("no record carries"),
        "{bronze}"
    );
    assert_eq!(bronze["broader"]["records"], 3, "{bronze}");
    // No hierarchy in the layers: no family to point at.
    let b = open(bare());
    let v = ok(
        &b,
        "query",
        json!({"model": "site", "count_only": true, "where": {"concept": {"path": "material", "value": SILVER}}}),
    );
    assert!(!v["resolved_as"].to_string().contains("broader"), "{v}");
}

/// Blind re-run M15: `not has_link` on a concept field was refused with no
/// alternative named, and the caller built a wrong negated union. A field of
/// any type takes `missing` / `has_value`, and the refusal says so.
#[test]
fn missing_and_has_value_work_on_any_field_and_the_has_link_refusal_names_them() {
    let s = open(base());
    let count = |w: Value| {
        ok(
            &s,
            "query",
            json!({"model": "site", "count_only": true, "where": w}),
        )["count"]
            .as_u64()
            .unwrap()
    };
    // Concept (the melted store): Quiet House has no material.
    assert_eq!(count(json!({"missing": {"path": "material"}})), 1);
    assert_eq!(count(json!({"has_value": {"path": "material"}})), 4);
    let v = ok(
        &s,
        "query",
        json!({"model": "site", "where": {"missing": {"path": "material"}}}),
    );
    assert_eq!(ids(&v), [site(5)], "{v}");
    assert_eq!(
        v["resolved_as"]["where"],
        json!({"not": {"has_value": {"path": "material"}}}),
        "{v}"
    );
    // The facet's own `missing` is the same number.
    let f = ok(
        &s,
        "query",
        json!({"model": "site", "count_only": true, "facets": [{"concept": {"field": "material"}}]}),
    );
    assert_eq!(f["facets"][0]["missing"], 1, "{f}");
    // Date (the tile rows): Gold Hall, Toy Factory and Old Forge are dated.
    assert_eq!(count(json!({"has_value": {"path": "built"}})), 3);
    assert_eq!(count(json!({"missing": {"path": "built"}})), 2);
    // Link (the edge table): Toy Factory and Quiet House have no parish.
    assert_eq!(count(json!({"missing": {"path": "parish"}})), 2);
    assert_eq!(
        count(json!({"has_value": {"path": {"guess": "parish"}}})),
        3
    );
    // A string field, which takes no other filter at all.
    let n = |w: Value| {
        ok(
            &s,
            "query",
            json!({"model": "parish", "count_only": true, "where": w}),
        )["count"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(
        (
            n(json!({"has_value": {"path": "title"}})),
            n(json!({"missing": {"path": "title"}}))
        ),
        (1, 1)
    );
    // Composes like any condition, and inside a hop.
    assert_eq!(
        count(json!({"all": [{"has_value": {"path": "built"}}, {"missing": {"path": "parish"}}]})),
        1
    );
    assert_eq!(
        count(json!({"on_link": {"path": "parish", "where": {"has_value": {"path": "title"}}}})),
        2
    );
    // The refusal that sent the blind caller the wrong way now names the way.
    let e = call(
        &s,
        "query",
        json!({"model": "site", "where": {"not": {"has_link": {"path": "material"}}}}),
    )
    .unwrap_err();
    assert!(
        e.contains("it takes a `concept` condition")
            && e.contains("{\"missing\": {\"path\": \"material\"}}"),
        "{e}"
    );
    // A grouping node holds no value: refused, not counted as always missing.
    let e = call(
        &s,
        "query",
        json!({"model": "site", "where": {"missing": {"path": "material_group"}}}),
    )
    .unwrap_err();
    assert!(e.contains("grouping node"), "{e}");
    // A field the tier excludes is REFUSED, never reported as missing: alone
    // and stacked on the full head that still holds its values.
    let (base_dir, graphs) = base().clone();
    let stack = Session::open(&Config {
        layers: vec![base_dir, tiered().0.clone()],
        graphs: vec![graphs],
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
    .expect("open");
    for t in [&open(tiered()), &stack] {
        for kind in ["missing", "has_value"] {
            let e = call(
                t,
                "query",
                json!({"model": "site", "count_only": true, "where": {kind: {"path": "secret"}}}),
            )
            .unwrap_err();
            assert!(
                e.contains("denied") && e.contains("out of scope for this tier"),
                "{kind}: {e}"
            );
        }
        // What the tier keeps is counted as on the full head.
        let v = ok(
            t,
            "query",
            json!({"model": "site", "count_only": true, "where": {"missing": {"path": "material"}}}),
        );
        assert_eq!(v["count"], 1, "{v}");
    }
    assert_eq!(
        count(json!({"has_value": {"path": "secret"}})),
        1,
        "the full head itself answers"
    );
    // The tool description names the condition.
    let tools = ros_madair_mcp::tools::tool_list(false).to_string();
    assert!(
        tools.contains("{\\\"missing\\\": {\\\"path\\\": FIELD}}"),
        "{tools}"
    );
}

/// The brief `source` keeps what qualifies the ONE answer (which layers or
/// fields a text search did not cover) and drops only what `overview` holds;
/// and it is never used while a layer is not verified.
#[test]
fn the_brief_source_keeps_what_qualifies_one_answer() {
    use ros_madair_mcp::protocol::compact;
    // The base head, copied and signed: its one layer is `verified`.
    let (head, graphs) = base().clone();
    let signed = scratch("tools-signed");
    for entry in std::fs::read_dir(&head).unwrap() {
        let p = entry.unwrap().path();
        if p.is_file() {
            std::fs::copy(&p, signed.join(p.file_name().unwrap())).unwrap();
        }
    }
    ros_madair_emit::sign_head(&signed, &scratch("tools-key").join("publisher.key")).unwrap();
    let s = open(&(signed, graphs));
    let full = ok(&s, "query", json!({"model": "site", "count_only": true}));
    assert_eq!(full["source"]["layers"][0]["trust"], "verified", "{full}");
    let answer = |s: &Session| {
        let mut v = ok(s, "query", json!({"model": "site", "count_only": true}));
        v["source"]["text_unindexed"] = json!([{"layer": 0, "model": "Site"}]);
        v["source"]["text_note"] = json!("text matches are not exhaustive");
        v["semantic"] = s.semantic.status_json();
        v
    };
    // First time in a session: whole (with an id).
    let mut first = answer(&s);
    compact(&s, "query", &mut first);
    assert!(
        first["source"]["layers"].is_array() && first["source"]["id"].is_string(),
        "{first}"
    );
    assert!(
        first["semantic"].as_str().unwrap().starts_with("absent:"),
        "{first}"
    );
    // Then brief, the caveats of this answer kept.
    let mut then = answer(&s);
    compact(&s, "query", &mut then);
    assert_eq!(
        then["source"],
        json!({"id": first["source"]["id"], "trust": "verified",
               "text_unindexed": [{"layer": 0, "model": "Site"}], "text_note": "text matches are not exhaustive"}),
    );
    assert_eq!(then["semantic"], "absent", "{then}");
    assert_eq!(then["count"], full["count"], "nothing else is touched");
    // `overview` is always whole; so is everything under --full-source.
    let mut o = answer(&s);
    compact(&s, "overview", &mut o);
    assert!(o["source"]["layers"].is_array(), "{o}");
    s.wire.full.set(true);
    let mut whole = answer(&s);
    compact(&s, "query", &mut whole);
    assert!(
        whole["source"]["layers"].is_array() && whole["semantic"].as_str().unwrap().len() > 20,
        "{whole}"
    );
    // An unsigned head is never abbreviated, however often it has been sent.
    let u = open(base());
    for n in 0..3 {
        let mut v = answer(&u);
        compact(&u, "query", &mut v);
        assert_eq!(v["source"]["layers"][0]["trust"], "unsigned", "{v}");
        assert!(
            v["source"].get("trust").is_none() && v["source"]["text_note"].is_string(),
            "{v}"
        );
        // `semantic` is not about trust: whole the first time, then cut.
        assert_eq!(v["semantic"].as_str().unwrap() == "absent", n > 0, "{v}");
    }
    // The tool list is what a caller reads before its first question: it was
    // 15.5 kB (22.6 kB with memory) and must not creep back.
    let list = ros_madair_mcp::tools::tool_list(false).to_string();
    assert!(list.len() < 13_300, "tools/list is {} bytes", list.len());
}

/// A layer whose only content is a `concept_labels.parquet` of `hidden` rows
/// (`(collection, concept, lang, text)`): the rows a head will carry itself
/// once its vocabulary source delivers `skos:hiddenLabel`.
fn hidden_labels_layer(tag: &str, rows: &[(&str, &str, &str, &str)]) -> std::path::PathBuf {
    let dir = scratch(tag);
    let values = rows
        .iter()
        .map(|(coll, concept, lang, text)| {
            format!("('{concept}','{coll}','{lang}','hidden','{text}')")
        })
        .collect::<Vec<_>>()
        .join(",");
    duckdb::Connection::open_in_memory()
        .unwrap()
        .execute_batch(&format!(
            "COPY (SELECT * FROM (VALUES {values}) t(concept_id, collection_id, lang, kind, text) \
             ORDER BY collection_id, concept_id) TO '{}' (FORMAT PARQUET)",
            dir.join("concept_labels.parquet").display()
        ))
        .unwrap();
    dir
}

/// Every place in `v` where a string holds one of `tokens`, as a JSON path —
/// keys too.
fn mentions(v: &Value, tokens: &[&str], at: &str, out: &mut Vec<String>) {
    match v {
        Value::String(s) if tokens.iter().any(|t| s.contains(t)) => {
            out.push(format!("{at} = {s:?}"))
        }
        Value::Array(a) => a
            .iter()
            .enumerate()
            .for_each(|(i, x)| mentions(x, tokens, &format!("{at}[{i}]"), out)),
        Value::Object(o) => {
            for (k, x) in o {
                if tokens.iter().any(|t| k.contains(t)) {
                    out.push(format!("{at}.{k} (key)"));
                }
                mentions(x, tokens, &format!("{at}.{k}"), out);
            }
        }
        _ => {}
    }
}

/// **Hidden labels** (known misspellings, legacy names) are for MATCHING. A
/// guess that is one resolves as it would through an alternative label and the
/// answer says a hidden label matched; a hidden label is never what a term is
/// called: not a slot's or a candidate's `label`, not a path, not a facet
/// bucket, not a `browse` listing, not a record.
#[test]
fn a_hidden_label_resolves_a_guess_and_is_never_shown_as_a_label() {
    const HIDDEN: [&str; 5] = ["goold", "sylver", "stoan", "mettle", "auld"];
    let overlay = hidden_labels_layer(
        "hidden-labels",
        &[
            (C_MATERIALS, GOLD_METAL, "en", "goold"),
            (C_MATERIALS, SILVER, "en", "sylver"),
            (C_MATERIALS, STONE, "en", "stoan"),
            (C_MATERIALS, METAL, "en", "mettle"),
            // One misspelling two terms share.
            (C_MATERIALS, GOLD_METAL, "en", "auld"),
            (C_MATERIALS, GOLD_PLASTIC, "en", "auld"),
        ],
    );
    let (head, graphs) = base().clone();
    let s = Session::open(&Config {
        layers: vec![head, overlay],
        graphs: vec![graphs],
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
    .expect("open");
    let plain = open(base());

    // Resolved through the hidden label, to what the alternative label gives.
    let by = |s: &Session, guess: &str| {
        ok(
            s,
            "query",
            json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": guess}}}}),
        )
    };
    let v = by(&s, "goold");
    let via_alt = by(&s, "aurum");
    assert_eq!(v["count"], 1, "{v}");
    assert_eq!(ids(&v), ids(&via_alt));
    assert_eq!(v["resolved_as"]["where"], via_alt["resolved_as"]["where"]);
    let slot_of = |v: &Value| {
        v["resolved_as"]["slots"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["slot"] == "where.concept.value")
            .unwrap()
            .clone()
    };
    let (hid, alt) = (slot_of(&v), slot_of(&via_alt));
    assert_eq!(hid["id"], GOLD_METAL);
    assert_eq!(hid["label"], "gold");
    assert_eq!(hid["path"], "Materials > metal > gold");
    assert_eq!(
        hid["matched"], "hidden label \"goold\" (declared+observed)",
        "{hid}"
    );
    assert_eq!(
        alt["matched"], "alternative label \"aurum\" (declared+observed)",
        "{alt}"
    );
    // Apart from saying what matched, the two slots are the same.
    for key in ["id", "label", "path", "records"] {
        assert_eq!(hid[key], alt[key], "{key}");
    }
    // The only mentions of the hidden label in the whole answer: the caller's
    // own guess, echoed, and `matched`.
    let mut found = Vec::new();
    mentions(&v, &HIDDEN, "", &mut found);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(
        found.iter().any(|f| f.contains(".guess = \"goold\"")),
        "{found:?}"
    );
    assert!(found.iter().any(|f| f.contains(".matched = ")), "{found:?}");
    // Without the layer the guess does not resolve that way.
    let none = by(&plain, "goold");
    let mut found = Vec::new();
    mentions(&none, &["hidden label"], "", &mut found);
    assert!(found.is_empty(), "{found:?}");

    // A hidden label two terms share: a choice, each candidate under its own name.
    let v = by(&s, "auld");
    let pending = slot(&v, "where.concept.value");
    assert_eq!(candidate_ids(pending), {
        let mut want = vec![GOLD_METAL.to_string(), GOLD_PLASTIC.to_string()];
        want.sort();
        want
    });
    for c in pending["candidates"].as_array().unwrap() {
        assert_eq!(c["label"], "gold", "{c}");
        assert!(
            c["matched"]
                .as_str()
                .unwrap()
                .starts_with("hidden label \"auld\""),
            "{c}"
        );
        let mut found = Vec::new();
        let mut rest = c.clone();
        rest.as_object_mut().unwrap().remove("matched");
        mentions(&rest, &HIDDEN, "", &mut found);
        assert!(found.is_empty(), "{found:?}");
    }

    // Nothing that LISTS or DISPLAYS terms shows one, and each answer is what
    // the head without the hidden labels gives.
    let stone_site =
        json!({"model": "site", "where": {"concept": {"path": "material", "value": STONE}}});
    for (tool, args) in [
        ("overview", json!({})),
        ("browse", json!({"model": "site"})),
        ("browse", json!({"model": "site", "field": "material"})),
        (
            "browse",
            json!({"model": "site", "field": "material", "concept": METAL}),
        ),
        (
            "browse",
            json!({"model": "site", "field": "material", "concept": GOLD_METAL}),
        ),
        (
            "query",
            json!({"model": "site", "count_only": true, "facets": [{"concept": {"field": "material"}}]}),
        ),
        (
            "query",
            json!({"model": "site", "count_only": true, "facets": [{"concept": {"field": "material", "rollup": true}}]}),
        ),
        (
            "query",
            json!({"model": "site", "where": {"concept": {"path": "material", "value": METAL}}}),
        ),
        ("query", stone_site),
        ("get", json!({"id": site(1)})),
        ("get", json!({"id": site(3)})),
        ("find", json!({"name": "Gold Hall"})),
    ] {
        let v = match call(&s, tool, args.clone()) {
            Ok(v) => v,
            Err(e) => panic!("{tool} {args}: {e}"),
        };
        let mut found = Vec::new();
        mentions(&v, &HIDDEN, "", &mut found);
        assert!(found.is_empty(), "{tool} {args}: {found:?}");
        let mut want = call(&plain, tool, args.clone()).unwrap();
        let mut got = v;
        // The layer stack differs (`source`, and the note that counts are of
        // the layers composed); nothing else may.
        for x in [&mut want, &mut got] {
            if let Some(o) = x.as_object_mut() {
                o.remove("source");
                o.remove("counts");
            }
        }
        assert_eq!(got, want, "{tool} {args}");
    }
    // Browsing TO a term by its hidden label: found, shown under its name.
    let v = ok(
        &s,
        "browse",
        json!({"model": "site", "field": "material", "concept": {"guess": "mettle"}}),
    );
    assert_eq!(v["concept"]["id"], METAL);
    assert_eq!(v["concept"]["label"], "metal");
    let kids: Vec<&str> = v["narrower"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["label"].as_str().unwrap())
        .collect();
    assert_eq!(kids, ["gold", "silver", "bronze"]);
    let mut found = Vec::new();
    mentions(&v, &HIDDEN, "", &mut found);
    assert!(found.iter().all(|f| f.contains("matched")), "{found:?}");

    // A term whose ONLY label is a hidden one has no display label: it is
    // shown by its id wherever it is named, listed or echoed, and the hidden
    // label still finds it.
    const GHOST: &str = "c0000000-0000-4000-8000-0000000000fe";
    let overlay = hidden_labels_layer("hidden-only", &[(C_MATERIALS, GHOST, "en", "ghostname")]);
    let (head, graphs) = base().clone();
    let s = Session::open(&Config {
        layers: vec![head, overlay],
        graphs: vec![graphs],
        policy: TrustPolicy::permissive(),
        languages: vec![],
        expansion: Default::default(),
    })
    .expect("open");
    for (tool, args) in [
        (
            "query",
            json!({"model": "site", "where": {"concept": {"path": "material", "value": GHOST}}}),
        ),
        ("browse", json!({"model": "site", "field": "material"})),
        (
            "browse",
            json!({"model": "site", "field": "material", "limit": 50}),
        ),
        (
            "browse",
            json!({"model": "site", "field": "material", "concept": GHOST}),
        ),
        ("overview", json!({})),
    ] {
        let v = ok(&s, tool, args.clone());
        let mut found = Vec::new();
        mentions(&v, &["ghostname"], "", &mut found);
        assert!(found.is_empty(), "{tool} {args}: {found:?}");
    }
    let v = ok(
        &s,
        "browse",
        json!({"model": "site", "field": "material", "limit": 50}),
    );
    let ghost = v["top"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == GHOST)
        .expect("listed");
    assert!(
        ghost.get("label").is_none(),
        "no name to show, so none is given: {ghost}"
    );
    let v = by(&s, "ghostname");
    let found_slot = slot_of(&v);
    assert_eq!(found_slot["id"], GHOST);
    assert!(
        found_slot["label"].is_null() || found_slot["label"] == GHOST,
        "{found_slot}"
    );
    assert!(
        found_slot["matched"]
            .as_str()
            .unwrap()
            .starts_with("hidden label \"ghostname\""),
        "{found_slot}"
    );
}
