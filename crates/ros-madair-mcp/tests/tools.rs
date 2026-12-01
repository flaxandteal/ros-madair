// SPDX-License-Identifier: AGPL-3.0-or-later
//! The four tools, in process (no stdio), against the fixture head: what
//! resolves, what comes back as a choice, and what is refused. The data and
//! every expected count are in `support/fixture.rs`.

use ros_madair_duck::TrustPolicy;
use ros_madair_mcp::session::{Config, Session};
use ros_madair_mcp::tools::call;
use serde_json::{json, Value};

#[path = "support/fixture.rs"]
mod fixture;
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
        .map(|a| a.iter().map(|r| r["id"].as_str().unwrap().to_string()).collect())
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
    assert!(rel.iter().any(|r| r["from"] == "Site" && r["field"] == "parish" && r["to"] == "Parish" && r["links"] == 3));
    assert!(rel.iter().any(|r| r["from"] == "Person" && r["field"] == "lives_in" && r["to"] == "Parish" && r["links"] == 1));
    let vocab = v["vocabularies"].as_array().unwrap();
    assert!(vocab.iter().any(|c| c["label"] == "Materials" && c["concepts"] == 7));
    assert!(vocab.iter().any(|c| c["label"] == "Colours" && c["concepts"] == 2));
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
        let v = ok(&s, "query", json!({"model": model, "where": {"concept": {"path": "material", "value": METAL}}}));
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
    assert_eq!(r["where"]["concept"], json!({"path": "material", "op": "descendant_or_self_of", "value": GOLD_METAL}));
    let slots = r["slots"].as_array().unwrap();
    let value = slots.iter().find(|x| x["slot"] == "where.concept.value").unwrap();
    assert_eq!(value["id"], GOLD_METAL);
    assert_eq!(value["label"], "gold");
    assert_eq!(value["path"], "Materials > metal > gold");
    assert_eq!(value["records"], 1);
    assert!(value["matched"].as_str().unwrap().contains("alternative label \"aurum\""), "{value}");
    let field = slots.iter().find(|x| x["slot"] == "where.concept.path").unwrap();
    assert_eq!(field["id"], "material");
    assert!(field["matched"].as_str().unwrap().contains("property P45 consists of"), "{field}");
    // The echo is itself a valid request and gives the same answer.
    let again = ok(&s, "query", json!({"model": r["model"], "where": r["where"]}));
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
    let metal = sl["candidates"].as_array().unwrap().iter().find(|c| c["id"] == GOLD_METAL).unwrap();
    assert_eq!(metal["path"], "Materials > metal > gold");
    assert_eq!(metal["records"], 1);
    assert_eq!(metal["in_scope"], "declared+observed");
    assert_eq!(metal["matched"], "preferred label");
    // A hint settles it; so does the field's scope on the other field.
    let v = ok(&s, "query", json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": "gold", "under": "plastic"}}}}));
    assert_eq!(ids(&v), [site(2)]);
    let v = ok(&s, "query", json!({"model": "site", "where": {"concept": {"path": "finish", "value": {"guess": "gold"}}}}));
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
    assert!(value["matched"].as_str().unwrap().contains("via \"silver\""), "{value}");
    // Alternatives that reach two different terms equally are a tie.
    let v = ok(&s, "query", json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": ["silver", "bronze"]}}}}));
    assert_eq!(candidate_ids(slot(&v, "where.concept.value")), [SILVER, BRONZE]);
}

#[test]
fn an_unmatched_term_lists_the_field_vocabulary_and_points_at_browse() {
    let s = open(base());
    let v = ok(&s, "query", json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": "zirconium"}}}}));
    let sl = slot(&v, "where.concept.value");
    assert_eq!(sl["status"], "unmatched");
    // Recall first: the whole (small) vocabulary of the field, never the colours.
    assert_eq!(sl["candidates"].as_array().unwrap().len(), 7);
    assert!(!candidate_ids(sl).contains(&RED.to_string()));
    assert!(sl["note"].as_str().unwrap().contains("`browse`"), "{sl}");
    // A term of another vocabulary: said, not offered.
    let v = ok(&s, "query", json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": "red"}}}}));
    let sl = slot(&v, "where.concept.value");
    assert_eq!(sl["status"], "unmatched");
    assert!(sl["note"].as_str().unwrap().contains("outside this field's scope"), "{sl}");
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
    assert!(sl["note"].as_str().unwrap().contains("no scope notes"), "{sl}");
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
    assert_eq!(c[0]["broader"], json!({"id": METAL, "label": "metal", "records": 3}));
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
    assert!(v["empty"]["note"].as_str().unwrap().contains("no record matches all"), "{v}");
}

#[test]
fn count_limit_and_paging() {
    let s = open(base());
    let v = ok(&s, "query", json!({"model": "site", "limit": 2}));
    assert_eq!(v["count"], 5);
    assert_eq!(ids(&v), [site(1), site(2)]);
    assert_eq!(v["more"], 3);
    let v = ok(&s, "query", json!({"model": "site", "limit": 2, "offset": 4}));
    assert_eq!(ids(&v), [site(5)]);
    assert!(v.get("more").is_none());
    for args in [json!({"model": "site", "count_only": true}), json!({"model": "site", "limit": 0})] {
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
    assert!(sl["note"].as_str().unwrap().contains("no link through Site.parish reaches Person"), "{sl}");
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
    assert_eq!(buckets[0], json!({"id": METAL, "label": "metal", "count": 3}));
    assert_eq!(f[0]["missing"], 1);
    assert!(f[1]["buckets"].as_array().unwrap().contains(&json!({"id": parish(1), "name": "Ardmore", "count": 2})));
}

#[test]
fn structure_checks_refuse_with_a_reason() {
    let s = open(base());
    // The operator does not fit the field's type.
    let e = call(&s, "query", json!({"model": "site", "where": {"concept": {"path": "built", "value": "x"}}})).unwrap_err();
    assert!(e.contains("'built' is a date field") && e.contains("needs a concept or reference field"), "{e}");
    assert!(e.contains("material"), "names fields that would fit: {e}");
    // A text condition on a head with no text index.
    let b = open(bare());
    let e = call(&b, "query", json!({"model": "site", "text": "hall"})).unwrap_err();
    assert!(e.contains("no text index"), "{e}");
    // Malformed arguments name the problem.
    let e = call(&s, "query", json!({"limit": 3})).unwrap_err();
    assert!(e.contains("bad arguments for `query`") && e.contains("missing field `model`"), "{e}");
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
    let e = call(&s, "query", json!({"model": "site", "where": {"concept": {"path": "secret", "value": HUSH}}})).unwrap_err();
    assert_eq!(e, want);
    let e = call(&s, "query", json!({"model": "site", "where": {"concept": {"path": {"guess": "secret"}, "value": HUSH}}})).unwrap_err();
    assert_eq!(e, want);
    let e = call(&s, "get", json!({"id": site(5), "fields": ["secret"]})).unwrap_err();
    assert_eq!(e, want);
    // It is not listed as a field, and the answer says a field is absent, no more.
    let v = ok(&s, "browse", json!({"model": "site"}));
    assert!(!v["fields"].as_array().unwrap().iter().any(|f| f["id"] == "secret"));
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
    assert_eq!(material["vocabulary"], json!({"observed": 5, "declared": 7, "collection": C_MATERIALS}));
    let parish_f = fields.iter().find(|f| f["id"] == "parish").unwrap();
    assert_eq!(parish_f["filter"], "link");
    assert_eq!(parish_f["links_to"], json!([{"model": "Parish", "links": 3}]));
    assert_eq!(fields.iter().find(|f| f["id"] == "built").unwrap()["filter"], "range");
    assert_eq!(fields.iter().find(|f| f["id"] == "label").unwrap()["filter"], "text");

    // The top of the material vocabulary, most used first, with roll-up counts.
    let v = ok(&s, "browse", json!({"model": "site", "field": "material"}));
    let top = v["top"].as_array().unwrap();
    assert_eq!(top[0], json!({"id": METAL, "label": "metal", "records": 3, "narrower": 3, "in_scope": "declared+observed"}));
    assert_eq!(top[1]["id"], PLASTIC);
    assert_eq!(top[2], json!({"id": STONE, "label": "stone", "records": 0, "in_scope": "declared"}));
    // One level down.
    let v = ok(&s, "browse", json!({"model": "site", "field": "material", "concept": {"guess": "metal"}}));
    assert_eq!(v["concept"]["records"], 3);
    let kids: Vec<&str> = v["narrower"].as_array().unwrap().iter().map(|k| k["label"].as_str().unwrap()).collect();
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
    assert!(record.contains("gold") && record.contains("1850"), "{record}");
    // Only `built`: the material is not hydrated at all.
    let v = ok(&s, "get", json!({"id": site(1), "fields": [{"guess": "date built"}]}));
    assert_eq!(v["fields"], json!(["built"]));
    let record = v["record"].to_string();
    assert!(record.contains("1850") && !record.contains("gold"), "{record}");
    let e = call(&s, "get", json!({"id": "nope"})).unwrap_err();
    assert!(e.contains("no record with id 'nope'"), "{e}");
}

#[test]
fn without_a_vocabulary_scope_is_observed_only_and_terms_are_ids() {
    let s = open(bare());
    let v = ok(&s, "overview", json!({}));
    assert_eq!(v["vocabularies"]["concepts"], 0);
    assert!(v["source"]["vocabulary"].as_str().unwrap().contains("none carried"), "{v}");
    // An id still filters (the default operator falls back to `is`).
    let v = ok(&s, "query", json!({"model": "site", "where": {"concept": {"path": "material", "value": GOLD_METAL}}}));
    assert_eq!(ids(&v), [site(1)]);
    assert_eq!(v["resolved_as"]["where"]["concept"]["op"], "is");
    // A name cannot match an id: unmatched, with the field's observed ids offered.
    let v = ok(&s, "query", json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": "gold"}}}}));
    let sl = slot(&v, "where.concept.value");
    assert_eq!(sl["status"], "unmatched");
    assert_eq!(candidate_ids(sl), [METAL, GOLD_METAL, SILVER, GOLD_PLASTIC]);
    assert!(sl["candidates"].as_array().unwrap().iter().all(|c| c["in_scope"] == "observed" && c["records"] == 1));
}

/// A text condition restricted to a field the text index does not cover is
/// refused, saying which fields are searchable; and `browse` does not offer a
/// text filter on such a field in the first place.
#[test]
fn a_text_condition_on_an_unindexed_field_is_refused_naming_the_searchable_fields() {
    // The full head indexes every string field: `label` takes a text filter.
    let s = open(base());
    let v = ok(&s, "query", json!({"model": "site", "where": {"text": {"query": "hall", "fields": ["label"]}}}));
    assert!(v["count"].as_u64().unwrap() > 0, "{v}");
    assert!(v["source"].get("text_unindexed_fields").is_none(), "{v}");

    // This head's index covers the record names only.
    let s = open(names_only());
    let v = ok(&s, "browse", json!({"model": "site"}));
    let label = v["fields"].as_array().unwrap().iter().find(|f| f["id"] == "label").unwrap().clone();
    assert_eq!(label["filter"], "none", "an unindexed string field takes no text filter: {label}");
    // Unrestricted text and the name descriptor still answer.
    let v = ok(&s, "query", json!({"model": "site", "text": "hall"}));
    assert!(v["count"].as_u64().unwrap() > 0, "{v}");
    let v = ok(&s, "query", json!({"model": "site", "where": {"text": {"query": "hall", "fields": [{"descriptor": "name"}]}}}));
    assert!(v["count"].as_u64().unwrap() > 0, "{v}");
    // Restricted to the unindexed field: an error, not "0 records".
    for w in [
        json!({"text": {"query": "hall", "fields": ["label"]}}),
        json!({"not": {"text": {"query": "hall", "fields": ["label"]}}}),
    ] {
        let e = call(&s, "query", json!({"model": "site", "where": w})).unwrap_err();
        assert!(e.contains("'label' is not in the text index of any layer"), "{e}");
        assert!(e.contains(r#"Indexed: {"descriptor": "description"}, {"descriptor": "name"}."#), "{e}");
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
    assert!(v["source"]["text_fields_note"].as_str().unwrap().contains("not exhaustive"), "{v}");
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
    let gaps = v["source"]["text_unindexed"].as_array().expect("gaps listed");
    assert!(gaps.iter().any(|g| g["layer"] == 1 && g["model"] == "Site"), "{v}");
    assert!(v["source"]["text_note"].as_str().unwrap().contains("not exhaustive"));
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
    let v = ok(&s, "query", json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": "gold"}}}}));
    let sl = slot(&v, "where.concept.value");
    let metal = sl["candidates"].as_array().unwrap().iter().find(|c| c["id"] == GOLD_METAL).unwrap();
    let mut chains = vec![metal["path"].as_str().unwrap().to_string()];
    chains.extend(metal["also_under"].as_array().unwrap().iter().map(|c| c.as_str().unwrap().to_string()));
    chains.sort();
    assert_eq!(chains, ["Colours > yellow > gold", "Materials > metal > gold"]);
    assert_eq!(metal["records"], 1, "the concept's own count");

    // What the query engine says each term matches on `material`.
    let matched = |id: &str| -> u64 {
        let v = ok(
            &s,
            "query",
            json!({"model": "site", "count_only": true,
                   "where": {"concept": {"path": "material", "value": id, "op": "descendant_or_self_of"}}}),
        );
        v["count"].as_u64().unwrap_or_else(|| panic!("no count for {id}: {v}"))
    };
    // Site 1 is gold, site 3 silver, site 4 metal itself: metal is 3. Gold is
    // also narrower than yellow, so site 1 counts there too.
    assert_eq!(matched(METAL), 3);
    assert_eq!(matched(YELLOW), 1);
    assert_eq!(matched(GOLD_METAL), 1);

    // `browse` of the field: the top terms and their roll-up counts.
    let v = ok(&s, "browse", json!({"model": "site", "field": "material"}));
    let count = |list: &Value, id: &str| -> Option<u64> {
        list.as_array().unwrap().iter().find(|c| c["id"] == id).map(|c| c["records"].as_u64().unwrap())
    };
    assert_eq!(count(&v["top"], METAL), Some(3), "{v}");
    assert_eq!(count(&v["top"], YELLOW), Some(1), "{v}");
    for c in v["top"].as_array().unwrap() {
        let id = c["id"].as_str().unwrap();
        assert_eq!(c["records"].as_u64().unwrap(), matched(id), "top term {id}: {v}");
    }
    // Beneath each parent: gold, with its one record.
    for parent in [METAL, YELLOW] {
        let v = ok(&s, "browse", json!({"model": "site", "field": "material", "concept": parent}));
        assert_eq!(v["concept"]["records"].as_u64().unwrap(), matched(parent), "{v}");
        assert_eq!(count(&v["narrower"], GOLD_METAL), Some(1), "gold beneath {parent}: {v}");
        for c in v["narrower"].as_array().unwrap() {
            let id = c["id"].as_str().unwrap();
            assert_eq!(c["records"].as_u64().unwrap(), matched(id), "term {id} beneath {parent}: {v}");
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
    let v = ok(&s, "query", json!({"model": "site", "where": {"concept": {"path": "finish", "value": STONE}}}));
    assert_eq!(v["count"], 0, "{v}");
    let c = v["empty"]["conditions"].as_array().unwrap();
    assert_eq!(c[0]["count"], 0);
    assert_eq!(c[0]["broader"], json!({"id": RED, "label": "red", "records": 1}), "{v}");
    // And red's own roll-up is what the query for red returns.
    let n = ok(
        &s,
        "query",
        json!({"model": "site", "count_only": true, "where": {"concept": {"path": "finish", "value": RED}}}),
    );
    assert_eq!(n["count"], 1);
    // On `material`, stone has no broader term with records: its Materials
    // position is top-level, and red has no record on this field.
    let v = ok(&s, "query", json!({"model": "site", "where": {"concept": {"path": "material", "value": STONE}}}));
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
    let v = ok(&s, "query", material(json!(["argentum", "silver", "white metal"])));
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
    assert_eq!((&slot["id"], &slot["used"]), (&json!(SILVER), &json!("silver")));
    let tied: Vec<&Value> = slot["other_match"][0]["ambiguous"].as_array().unwrap().iter().map(|c| &c["id"]).collect();
    assert_eq!(slot["other_match"][0]["guess"], "gold leaf");
    assert_eq!(tied, [GOLD_METAL, GOLD_PLASTIC]);
    // One name: nothing added.
    let v = ok(&s, "query", material(json!("silver")));
    let slot = &v["resolved_as"]["slots"][0];
    assert!(slot.get("used").is_none() && slot.get("no_match").is_none(), "{slot}");
    // Model and field slots say the same.
    let v = ok(
        &s,
        "query",
        json!({"model": {"guess": ["qqqq", "site"]},
               "where": {"concept": {"path": {"guess": ["xyzzy", "surface colour"]}, "value": RED}}}),
    );
    let slots = v["resolved_as"]["slots"].as_array().unwrap_or_else(|| panic!("{v}"));
    let model = slots.iter().find(|x| x["slot"] == "model").unwrap();
    assert_eq!((&model["used"], &model["no_match"]), (&json!("site"), &json!(["qqqq"])), "{model}");
    let field = slots.iter().find(|x| x["slot"] == "where.concept.path").unwrap();
    assert_eq!(field["id"], "finish");
    assert_eq!((&field["used"], &field["no_match"]), (&json!("surface colour"), &json!(["xyzzy"])), "{field}");
}

/// Blind-test finding 3. A concept facet rolls up by default; `rollup: false`
/// counts each record under exactly the term it carries. Either way the facet
/// says which.
#[test]
fn a_concept_facet_counts_own_values_when_asked_and_says_which_it_did() {
    let s = open(base());
    let facet = |s: &Session, spec: Value| {
        ok(s, "query", json!({"model": "site", "count_only": true, "facets": [{"concept": spec}]}))["facets"][0].clone()
    };
    let count = |f: &Value, id: &str| f["buckets"].as_array().unwrap().iter().find(|b| b["id"] == id).map(|b| b["count"].clone());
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
    assert!(f["counts"].as_str().unwrap().contains("no hierarchy"), "{f}");
    assert_eq!(count(&f, METAL), Some(json!(1)));
    // The tool description tells the caller the switch exists.
    let tools = ros_madair_mcp::tools::tool_list(true).to_string();
    assert!(tools.contains("rollup false counts it under exactly the term it carries"), "{tools}");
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
    let v = ok(&s, "get", json!({"id": building(1), "fields": ["role", {"guess": "key holder"}]}));
    assert_eq!(v["fields"], json!(["role", "keyholder"]));
    assert_eq!(
        v["record"],
        json!({"profile": {"role": "Depot", "keyholder": [{"id": building(2), "name": "Gate Lodge"}, {"id": building(3)}]}}),
        "{v}"
    );
    let v = ok(&s, "get", json!({"id": building(1), "fields": ["floors"]}));
    assert_eq!(v["record"], json!({"profile": {"floors": 2}}), "{v}");
    // The id bare, as a result row, and as a URL ending in it.
    for args in [json!(building(2)), json!({"id": {"id": building(2), "name": "Gate Lodge"}}),
                 json!({"id": format!("https://example.org/resources/{}", building(2))}),
                 json!({"id": format!(" {} ", building(2))})] {
        let v = ok(&s, "get", args.clone());
        assert_eq!(v["id"], building(2), "{args}");
        assert_eq!(v["name"], "Gate Lodge", "{args}");
    }
    // Over the protocol too: `arguments` may be the id string for `get` only.
    let line = |tool: &str, args: Value| {
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}}).to_string()
    };
    let reply = ros_madair_mcp::protocol::handle_line(&s, &line("get", json!(building(2)))).unwrap();
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    assert!(reply["result"]["content"][0]["text"].as_str().unwrap().contains("Gate Lodge"), "{reply}");
    let reply = ros_madair_mcp::protocol::handle_line(&s, &line("overview", json!("x"))).unwrap();
    assert_eq!(reply["error"]["code"], -32602, "{reply}");
    // With a title cache (the fixture head) the link has both id and name, where
    // hydration alone gives the name only.
    let b = open(base());
    let v = ok(&b, "get", json!({"id": site(1), "fields": ["parish"]}));
    assert_eq!(v["record"]["parish_group"][0]["parish"], json!({"id": parish(1), "name": "Ardmore"}), "{v}");
}

/// Blind-test finding 2. Candidates of a choice where one is a broader term of
/// another say so on both, and the slot says what choosing the broader means.
#[test]
fn a_choice_between_a_term_and_its_narrower_term_says_one_contains_the_other() {
    let s = open(base());
    let v = ok(&s, "query", json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": ["metal", "silver"]}}}}));
    let sl = slot(&v, "where.concept.value");
    assert_eq!(sl["status"], "ambiguous");
    let cand = |id: &str| sl["candidates"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap().clone();
    assert_eq!(cand(METAL)["contains"], json!([SILVER]));
    assert!(cand(METAL).get("within").is_none());
    assert_eq!(cand(SILVER)["within"], json!([METAL]));
    assert!(cand(SILVER).get("contains").is_none());
    assert!(sl["note"].as_str().unwrap().contains("choosing a broader one also matches the records of the narrower ones"), "{sl}");
    // Siblings: neither contains the other, and nothing is said.
    let v = ok(&s, "query", json!({"model": "site", "where": {"concept": {"path": "material", "value": {"guess": ["silver", "bronze"]}}}}));
    let sl = slot(&v, "where.concept.value");
    assert!(sl["candidates"].as_array().unwrap().iter().all(|c| c.get("contains").is_none() && c.get("within").is_none()), "{sl}");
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
    assert!(tools.contains("domain_class") && tools.contains("ontology classes"), "{tools}");
    assert!(ok(&with, "overview", json!({})).get("ontology").is_none());

    let without = open(plain());
    assert!(!without.has_ontology());
    let text = instructions(without.has_ontology());
    assert!(!text.contains("Use standard ontology terms") && !text.contains("CIDOC"), "{text}");
    assert!(text.contains("carry no ontology classes or properties"), "{text}");
    let tools = tool_list(without.has_ontology()).to_string();
    for word in ["domain_class", "\"property\"", "\"class\"", "ontology", "P45", "E53"] {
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
    assert!(init["result"]["instructions"].as_str().unwrap().contains("carry no ontology"), "{init}");
    // A guess still works by name, and one sent anyway with a class is told why it fails.
    let v = ok(&without, "query", json!({"model": {"guess": "buildings"}}));
    assert_eq!(v["count"], 3, "{v}");
    let v = ok(&without, "query", json!({"model": {"guess": "buildings", "class": "E22"}}));
    assert_eq!(slot(&v, "model.class")["status"], "unmatched", "{v}");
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
    ] {
        let e = match call(&s, tool, args.clone()) {
            Err(e) => e,
            Ok(v) => panic!("{tool} {args}: answered {v}"),
        };
        assert!(e.contains(&want), "{tool} {args}: {e}");
    }
    // The overview does not describe it, and what is kept still answers.
    let v = ok(&s, "overview", json!({}));
    let names: Vec<&str> = v["models"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Site", "Parish"], "{v}");
    assert!(!v["relationships"].to_string().contains("Person"), "{v}");
    assert_eq!(v["source"]["excluded_models"], json!([G_PERSON]));
    let v = ok(&s, "query", json!({"model": "site", "count_only": true}));
    assert_eq!(v["count"], 5, "{v}");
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
    let report = v["source"]["multi_writer_nodegroups"].as_array().expect("reported");
    assert!(!report.is_empty());
    let material = report
        .iter()
        .find(|r| r["nodegroup"] == ng(G_SITE, MATERIAL))
        .unwrap_or_else(|| panic!("{v}"));
    assert_eq!(material["layers"], json!([0, 1]));
    assert_eq!(material["field_group"], "Site: material");
    assert!(material["resources"].as_u64().unwrap() >= 1);
    assert!(v["source"]["multi_writer_note"].as_str().unwrap().contains("replaces"));
    // A single head has nothing to report, and other answers do not carry it.
    let one = open(fixture::base());
    assert!(ok(&one, "overview", json!({}))["source"].get("multi_writer_nodegroups").is_none());
    let v = ok(&s, "query", json!({"model": "site", "count_only": true}));
    assert!(v["source"].get("multi_writer_nodegroups").is_none());
}
