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
