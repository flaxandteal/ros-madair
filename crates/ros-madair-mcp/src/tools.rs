// SPDX-License-Identifier: AGPL-3.0-or-later
//! The tools: `overview`, `query`, `browse`, `get`, and the two that work
//! from a record's NAME rather than a model and a filter, `find`
//! ([`crate::entity`]) and `scene` ([`crate::scene`]). Each returns one compact
//! JSON object and always carries a `source` block (the wire sends it whole
//! once and in brief after: [`crate::protocol`]).

use std::collections::{HashMap, HashSet};

use ros_madair_duck::SummaryAnswer;
use ros_madair_query::{Expr, FacetKey, FacetSpec, Measure, ModelRef, Query};
use ros_madair_resolve::{decide_ranked, ranked, score, Guess, Status};
use serde_json::{json, Map, Value};

use crate::fields::{filter_of, Want};
use crate::request::{BrowseRequest, GFacet, GetRequest, QueryRequest, Scalar, Slot};
use crate::resolve::{Plan, Resolver};
use crate::session::{Scope, Session};
use crate::slots::{CandidateOut, Log, Pick, CANDIDATE_CAP};

/// Rows a `query` returns when `limit` is not given, and the most it will.
pub const DEFAULT_LIMIT: u32 = 10;
pub const MAX_LIMIT: u32 = 100;
/// Entries a `browse` page holds by default, and at most.
pub const DEFAULT_PAGE: u32 = 50;
pub const MAX_PAGE: u32 = 200;
/// A `get` answer larger than this (JSON characters) is not returned whole.
pub const MAX_RECORD_CHARS: usize = 24_000;

/// What step 2 of the instructions says about ontology terms when the models
/// carry some.
const ONTOLOGY_YES: &str =
    " Use standard ontology terms (e.g. CIDOC-CRM classes and properties) where \
you know them.";
/// And when they carry none.
const ONTOLOGY_NO: &str =
    " The models here carry no ontology classes or properties: guess by name only \
and leave \"class\", \"domain_class\" and \"property\" out.";

/// The server `instructions`: the generic system prompt of the design note.
/// `ontology` = whether any model or field carries an ontology class or
/// property ([`Session::has_ontology`]); the advice to use ontology terms is
/// given only then.
pub fn instructions(ontology: bool) -> String {
    format!(
        "You can query a knowledge base through the tools below. You do not know its \
schema or vocabularies in advance.\n\
\n\
1. Call `overview` once to see the kinds of record, how they relate, and counts.\n\
2. Write your query with your best guess at names, as {{\"guess\": \"…\"}}.{} For a vocabulary term, give the word and, \
if you can, a broader term it falls under ({{\"guess\": \"gold\", \"under\": \"metals\"}}).\n\
3. When unsure of a name, give two or three alternative names for the same thing \
({{\"guess\": [\"quicksilver\", \"mercury\"]}}); the best match is used, and \"resolved_as\" says which \
name it was and what became of the others.\n\
4. Call `query`. If it answers, check the \"resolved_as\" section says what you meant. If it returns \
\"needs_choice\", pick by path and record count, and call again with the ids.\n\
5. If a result is empty, read the per-condition counts in \"empty\" before rephrasing.\n\
Never invent ids. Use `browse` to walk a field's vocabulary or a model's fields, or with \"describe\" to list \
the terms or fields nearest a description.\n\
When you have a NAME rather than a kind of record (a person, a place, \"the innkeeper\"), call `find`: it \
lists the records the name may mean, across all kinds, and says what found each. It answers \"unique\" only \
when exactly one record has that name word for word; otherwise choose from the candidates, never assume the first. To read up on \
one or a few records in one call, use `scene` (their fields, what they link to and what links to them, and \
the dated entries around them in order); check \"complete\" and \"truncated\" before concluding that \
something is absent.\n\
Every answer has a \
\"source\" saying which layers it came from and whether they are signed. While every layer is verified it is \
brief ({{\"id\", \"trust\": \"verified\"}}) and `overview` gives it in full; an answer carries it in full \
whenever a layer is not verified or the layers have changed. Report it if asked.",
        if ontology { ONTOLOGY_YES } else { ONTOLOGY_NO }
    )
}

fn slot_schema(what: &str, ontology: bool) -> Value {
    let mut schema = json!({
        "description": format!("{what}: an exact reference (string) or a guess object."),
        "anyOf": [
            {"type": "string"},
            {"type": "object", "properties": {
                "guess": {"description": "A name, or a list of alternative names for the one thing meant.",
                          "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
                "under": {"description": "A broader term or a path 'a > b' it falls under; a list gives alternatives.",
                          "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
                "kind": {"enum": ["name", "description"], "description": "'description' matches scope notes instead of names; the result is always a list to choose from."},
                "class": {"type": "string", "description": "Ontology class the candidate MUST carry (model: its root class; field: the field's own class). Full IRI, local name, prefixed name, bare code (E53) or label (Place). Where the server has the ontology, a class beneath the one you give also counts (E39 Actor finds people and groups), and when no model is of that class or beneath it the nearest broader one is tried and the answer says so."},
                "domain_class": {"type": "string", "description": "Field guesses only: class the field's parent node must carry."},
                "property": {"type": "string", "description": "Field guesses only: ontology property (P45, 'consists of', schema:name). Strong evidence, not a filter."}
            }, "required": ["guess"]},
            {"type": "object", "description": "The typed forms {\"class\": IRI} (model) or {\"property\": IRI} (link field), matched exactly."}
        ]
    });
    if !ontology {
        // Nothing to match them against: not offered at all.
        if let Some(any) = schema["anyOf"].as_array_mut() {
            any.truncate(2);
            if let Some(props) = any[1]["properties"].as_object_mut() {
                for k in ["class", "domain_class", "property"] {
                    props.remove(k);
                }
            }
        }
    }
    schema
}

/// A slot after the first: the guess object is spelt out once, on `query`'s
/// "model" (and in the instructions); elsewhere the schema only says it is one.
fn slot_ref(what: &str) -> Value {
    json!({
        "description": format!("{what}: an exact id / alias (string) or a guess object, as `query` \"model\"."),
        "anyOf": [{"type": "string"}, {"type": "object"}]
    })
}

/// What the instructions add for a server started with a memory directory.
const MEMORY_INSTRUCTIONS: &str = "\n\
This server also REMEMBERS: `remember` records a fact you have learnt (a value of a field of an existing \
record, or a new record) in your own layer over the knowledge base. What you remember is yours, not the \
base's: every answer marks it \"remembered\", so tell what you were told from what is established. You can \
forget or replace your own facts; you cannot retract a fact of the base. When you find you filed something \
wrongly, replace or forget the earlier fact and say WHY in a sentence (\"because\"): it is kept as history with \
your reason, for you in a later conversation and for whoever reads your layer. It writes text, numbers, true/false, \
dates, vocabulary terms (a field's kind, status or type: store those as the TERM, not as prose in a description), \
links to records, and geometry (GeoJSON). Where a record holds several entries of one group of fields (an NPC's \
ties, each with a person and a kind), you can add an entry or CHANGE one: name the entry by what it says \
(\"entry\": {\"tie_with\": \"Marta\"}) and set what is now true (\"set\": {\"tie_kind\": \"Enemy\"}); the record's other \
entries are untouched and yours is seen in place of the base's. `browse` on a model marks the few fields that \
cannot be written.";

/// What the instructions add when the stack holds a memory layer other than
/// the server's own (one given with `--layer`): how to tell whose word a
/// value is.
const STACK_INSTRUCTIONS: &str = "\n\
WHOSE WORD IT IS: this knowledge base is a stack of layers, listed by `overview` under \"source\" with a short \
label (NAME@KEY), signer, trust and \"kind\": \"published\" (the established base) or \"remembered\" (what one \
agent recorded for itself: its word, not established, and written from its own point of view, so \"I\" and \"me\" \
there mean that layer's owner). Whatever carries no mark is published. A result, candidate, record, link or dated \
entry a memory layer supplies is marked \"remembered\" with the \"layer\" it is from (\"layers\" when several). \
\"also_new_in\" on a candidate or record: other layers separately made a record of the same name, probably the same \
thing recorded in parallel, so read them together and do not count them twice. In `get` and `scene`, \
\"remembered\".\"facts\" gives a remembered value's \"note\" (often where its writer learnt it) and \"at\" (when it \
was remembered, UTC): of several copies of one thing, the newest is usually the current one. \"replaces_earlier\" on \
a fact: its writer retracted that many earlier facts in its favour (\"because\": the reason given); pass \
\"history\": true to `get` or `scene` to read what was believed before (\"remembered\".\"history\"). \
\"not_shown\" names layers that hold a value for a field which is not shown, because a single-valued field shows \
one value (the topmost layer's): the value shown may then not be the newest.";

/// What `get` and `scene` add to their descriptions where a memory layer is
/// read (the server's own, or one given with `--layer`).
const HISTORY_NOTE: &str = " A remembered fact that took the place of earlier ones says \"replaces_earlier\" (how many) and \"because\" (the reason its writer gave). \"history\": true adds \"remembered\".\"history\": the facts that were forgotten or replaced, oldest first, each with what it said (\"was\"), when it was remembered (\"at\") and \"retracted\", \"how\" (replaced or forgotten) and \"because\". They are history: no query, facet or `find` matches them.";

/// And when `overview` carries the field list (`--memory-fields`, on unless
/// turned off).
const MEMORY_FIELDS_INSTRUCTIONS: &str = "\n\
`overview` lists every model's fields under \"memory\".\"fields\" (name, type, whether a record holds one or \
several, whether it can be written): look there for the field that fits a fact BEFORE writing it as text.";

/// And when the server has a branch library (`--branches`).
const GRAFT_INSTRUCTIONS: &str = "\n\
When what you learn fits NO field a model has, `graft` can add a published branch of fields to the model in your \
layer (the record keeps its model and its id); `overview` lists the branches under \"memory\".\"branches\". Look \
for a fitting field first.";

/// And when the server has the ontology (`--ontology`), with a library or
/// without one: `extend`, and where it stands beside `graft`.
const EXTEND_INSTRUCTIONS: &str = "\n\
When what you learn fits no field, `extend` adds ONE field (or one field group) to a model in your layer: you \
state its ontology class and the ontology property from the node it goes under. ORDER OF PREFERENCE: (1) a field \
the model already has; (2) a published branch (`graft`), where the server offers branches: a branch is reusable \
and can be grafted into more than one model; (3) `extend`, for a single node that neither covers. Put the new \
field where the ontology says it belongs (a postcode under the model's place group, not flat on the model): \
`overview` \"map\" shows each model's groups with their classes, and `extend` without \"at\" finds the node.";

/// The instructions for `session`: [`instructions`], plus the paragraph on
/// `remember` when it has a memory directory.
pub fn instructions_for(session: &Session) -> String {
    let mut text = instructions(session.has_ontology());
    if session.labelled() {
        text.push_str(STACK_INSTRUCTIONS);
    }
    if session.memory.is_some() {
        text.push_str(MEMORY_INSTRUCTIONS);
        if session.memory_fields {
            text.push_str(MEMORY_FIELDS_INSTRUCTIONS);
        }
        if session.grafting_offered() {
            text.push_str(GRAFT_INSTRUCTIONS);
        }
        if session.extending_offered() {
            text.push_str(EXTEND_INSTRUCTIONS);
        }
        if let Some(cap) = crate::memory::TextCap::of(session) {
            text.push_str(&format!(
                "\nEXPERIMENTAL TEXT CAP: this server refuses free text longer than {} characters in `remember` (a text \
field's value, a \"note\", a new record's \"description\"); a record's name may be up to {}. So record what you \
learn as STRUCTURE, not prose: dates, numbers, true/false, vocabulary terms, links between records, and a new \
record for each new person, place, thing or event.",
                cap.text, cap.name
            ));
        }
    }
    if let Some(languages) = session.base_form_hint() {
        text.push_str(&crate::lang::instructions(&languages));
    }
    text
}

/// `tools/list` for `session`: [`tool_list`], plus `remember` when (and only
/// when) the server was started with a memory directory.
pub fn tool_list_for(session: &Session) -> Value {
    let mut list = tool_list(session.has_ontology());
    if session.base_form_hint().is_some() {
        // Said where the name is typed, as well as once in the instructions.
        for tool in list["tools"].as_array_mut().unwrap() {
            let note = match tool["name"].as_str() {
                Some("find") => crate::lang::FIND_NOTE,
                Some("query") => crate::lang::QUERY_NOTE,
                _ => continue,
            };
            let text = format!("{}{note}", tool["description"].as_str().unwrap_or_default());
            tool["description"] = json!(text);
        }
        if let Some(scene) = list["tools"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|t| t["name"] == "scene")
        {
            let about = &mut scene["inputSchema"]["properties"]["about"]["description"];
            *about = json!(format!(
                "{}{}",
                about.as_str().unwrap_or_default(),
                crate::lang::SCENE_NOTE
            ));
        }
    }
    if session.labelled() {
        // Said where the answers are read, as well as once in the instructions.
        for tool in list["tools"].as_array_mut().unwrap() {
            let note = match tool["name"].as_str() {
                Some("get") | Some("scene") => " In a stack with memory layers, \"remembered\" says what a memory layer supplied and from which \"layer\", with the writer's \"note\" and \"at\" (when it was remembered); \"not_shown\" names layers whose value for a field a higher layer's value hides.",
                Some("find") => " A candidate from a memory layer is marked \"remembered\" with its \"layer\"; \"also_new_in\" names other layers that made a record of the same name.",
                Some("query") => " A result from a memory layer is marked \"remembered\" with its \"layer\"; an unmarked result is published.",
                Some("overview") => " Lists the layers with label, signer, trust and kind (published or remembered).",
                _ => continue,
            };
            let text = format!("{}{note}", tool["description"].as_str().unwrap_or_default());
            tool["description"] = json!(text);
        }
    }
    if session.memory.is_some() || session.labelled() {
        // Where a memory layer is read, its retracted facts can be asked for.
        for tool in list["tools"].as_array_mut().unwrap() {
            if !matches!(tool["name"].as_str(), Some("get") | Some("scene")) {
                continue;
            }
            let text = format!(
                "{}{HISTORY_NOTE}",
                tool["description"].as_str().unwrap_or_default()
            );
            tool["description"] = json!(text);
            tool["inputSchema"]["properties"]["history"] = json!({"type": "boolean", "description": "Also list the remembered facts that were later forgotten or replaced, with when and why."});
        }
    }
    if session.memory.is_some() {
        let tools = list["tools"].as_array_mut().unwrap();
        tools.push(json!({
            "name": "remember",
            "description": format!("Record facts you have learnt, in YOUR memory layer over the knowledge base (the base itself is never changed). Each fact: \"about\" (a record id; or a name, taken only if `find` calls it unique; or {{\"new\": {{\"model\": MODEL, \"name\": \"…\", \"description\"?: \"…\"}}}} for a record that does not exist yet) and \"set\": {{FIELD: VALUE, …}} (field aliases as `browse` lists them). A value is a string, a number, true/false, a date (YYYY, YYYY-MM, YYYY-MM-DD) as a string, a vocabulary term (id, label or {{\"guess\": …}}; a list of them where the field holds several), for a link field a record id or exact name (or a list), or for a geometry field a GeoJSON Geometry, Feature or FeatureCollection (positions are [longitude, latitude]; polygon rings must be closed). Everything is checked first against the models and vocabularies and anything wrong is REFUSED with the reason, never adjusted (a term that is not in the field's vocabulary is refused, naming the nearest terms it has; a malformed geometry is refused, saying where); if a name is ambiguous the answer is \"needs_choice\" and nothing at all is written. A field that holds a list gains the value beside what is there. A single-valued field that already has a value needs \"replace\": true: over a value of the base yours then stands in for it in your view only; over a value of your own yours takes its place and the earlier one is kept as history. The name and description you give a record in \"new\" ARE its name and description fields where the model has them: correct one by setting that field with \"replace\": true. On a field that holds a list, \"replace\": true REMOVES your OWN earlier entries of it on that record (never the base's) and leaves only what this fact sets; it applies to EVERY field the fact sets, so never put a list you mean to add to in a fact with \"replace\": true (send two facts). The answer says under \"replace\" and \"removed\" what went, by what each entry said. ENTRIES: fields that `browse` shows under one group (GROUP.FIELD) make one entry when set together, and a record may hold several entries. To CHANGE one entry and leave the others, name it: \"entry\": {{FIELD: the value it has now}} (it must match exactly one entry; a refusal lists the entries with their tile ids) or \"replaces\": TILE_ID; \"set\" then gives only what changes and the entry's other fields are kept (a value set for a field that holds several links or terms in ONE entry takes the place of that whole list: \"no_longer_says\" names what the entry dropped). Changing an entry of the base puts yours in its place in your view (\"stands_in_for\"); forgetting yours brings the base's back. A field of a group NESTED under another group is written under one entry of that group: the only one the record has, the one \"entry\" names, the one \"under\": TILE_ID names, or a new one (\"under\": \"new\", or automatically when the record has none). \"note\" keeps where you learnt it: it is stored in your layer with the fact and the time, and whoever reads your layer sees both (it is not searchable). To drop facts give \"forget\": [TILE_ID, …] (what was remembered under a forgotten entry goes with it). Only your own facts can be forgotten: an entry of the base can be changed in your view but not removed. SAY WHY: when you forget a fact or replace one (\"replaces\", \"replace\", \"entry\"), give \"because\": one sentence on why the earlier fact was wrong (at most {BECAUSE} characters), beside \"forget\" for the facts forgotten, or inside the fact that replaces. The retracted fact is not erased: it leaves every query, `find` and `scene`, and is kept as history with your reason, for you later and for whoever reads your layer; a fact that replaced another is marked \"replaces_earlier\" with its \"because\". The answer says \"no_reason\" when you gave none, and \"reasons_not_kept\" when you gave one on a fact that replaced nothing (a first statement, an addition, or the same thing said again): a reason is kept only with a fact that replaces or retracts another, so where you learnt something goes in \"note\". A NEW record whose name a record of ANOTHER model already has is refused, showing that record: use it if it is the same thing, or pass \"separate\": true in \"new\" if yours is a different thing of the same name. \"dry_run\": true checks without writing. \"list\": true writes nothing and lists what you have remembered, oldest first (tile id, record, fields, note, when), \"limit\" / \"offset\" paging it; with \"history\": true it lists instead what you have forgotten or replaced (what each said, when, why). At most {MAX} facts per call; each call rewrites your layer, so send related facts together. Every read marks what came from here \"remembered\": a record or result as \"record\" (it exists only because you remembered it) or \"facts\" (a base record carrying facts of yours; `get` and `scene` list them with their tile ids and \"at\", when each was remembered), a link target as \"link\" or \"record\", a timeline entry as true.", MAX = crate::memory::MAX_FACTS, BECAUSE = crate::memory::BECAUSE_CHARS),
            "inputSchema": {"type": "object", "properties": {
                "facts": {"type": "array", "items": {"type": "object", "properties": {
                    "about": {"description": "A record id or unique name, or {\"new\": {\"model\", \"name\", \"description\"?, \"allow_duplicate\"?, \"separate\"?}}. \"allow_duplicate\": another record of that model has the name; \"separate\": a record of ANOTHER model has it and yours is a different thing."},
                    "set": {"type": "object", "description": "Field alias → value: a string, number, boolean, date string, vocabulary term (or a list), record id or name (or a list), or a GeoJSON object for a geometry field."},
                    "note": {"type": "string", "description": "Where or from whom you learnt it."},
                    "replace": {"type": "boolean", "description": "Put this value in place of a single-valued field's value; on a list field, REMOVE your own earlier entries of it (it applies to every field in \"set\")."},
                    "replaces": {"type": "string", "description": "The tile id of the entry this fact changes: an earlier remembered fact (it is forgotten) or an entry of the base (yours stands in for it). The entry's other fields are kept."},
                    "entry": {"type": "object", "description": "The entry this fact changes, named by what it says now: field alias → value, matching exactly one entry of that field group on the record. With a field nested under that group in \"set\", the entry to write under."},
                    "under": {"type": "string", "description": "For a nested field: the tile id of the parent entry to write under, or \"new\" for a new one. Not needed when the record has one such entry or none."},
                    "because": {"type": "string", "description": "When this fact replaces another (\"replaces\", \"replace\", \"entry\"): why the earlier one was wrong, in a sentence. Kept with the retracted fact and shown with this one; not kept when the fact replaces nothing."}
                }, "required": ["about", "set"], "additionalProperties": false}},
                "forget": {"type": "array", "items": {"anyOf": [{"type": "string"}, {"type": "object", "properties": {"tile": {"type": "string"}, "because": {"type": "string"}}, "required": ["tile"], "additionalProperties": false}]}, "description": "Tile ids of remembered facts to retract; or {\"tile\", \"because\"} to give one of them its own reason."},
                "because": {"type": "string", "description": "Why the facts in \"forget\" are retracted, in a sentence. Kept with them as history."},
                "history": {"type": "boolean", "description": "\"list\": list the facts you have forgotten or replaced instead of the live ones."},
                "dry_run": {"type": "boolean"},
                "list": {"type": "boolean", "description": "List what is remembered instead of writing."},
                "limit": {"type": "integer", "minimum": 1, "maximum": crate::memory::MAX_FACTS, "description": format!("\"list\": facts per page (default {}).", crate::memory::LIST_PAGE)},
                "offset": {"type": "integer", "minimum": 0, "description": "\"list\": facts to skip."}
            }, "additionalProperties": false}
        }));
    }
    if let (true, Some(library)) = (
        session.memory.is_some() && session.grafting_offered(),
        &session.branches,
    ) {
        let tools = list["tools"].as_array_mut().unwrap();
        tools.push(json!({
            "name": "graft",
            "description": format!("Add a published BRANCH (a small group of fields, checked against the base's ontology) to a model, in YOUR memory layer, when what you have learnt fits no field the model has. The record keeps its model and its id; the model gains the branch's fields, and you then set them with `remember`. Use it sparingly: first look for a field that fits (`overview` lists the fields; `browse` describes them). Branches on offer: {NAMES} (`overview` lists each with its fields under \"memory\".\"branches\"). Give \"branch\", \"into\" (the model), \"property\" (the ontology property that runs from the model's class to the branch's root class) and \"because\" (one sentence, at most {BECAUSE} characters, on why the model needs it); \"at\" names a field group to attach under instead of the model itself. Everything is checked and anything wrong is REFUSED with the reason, never adjusted: a property the ontology does not allow between the two classes (the refusal names its declared domain and range and the properties that would be valid), a branch the model already has elsewhere, a branch whose field names the model already uses. Grafting the same branch at the same place twice is a no-op that says so. A graft cannot be undone and a grafted branch cannot be changed. \"dry_run\": true checks without writing.", NAMES = if library.branches.is_empty() { "none".to_string() } else { library.branches.iter().map(|b| b.name.as_str()).collect::<Vec<_>>().join(", ") }, BECAUSE = crate::memory::BECAUSE_CHARS),
            "inputSchema": {"type": "object", "additionalProperties": false, "required": ["branch", "into", "property"], "properties": {
                "branch": {"type": "string", "description": "The branch, by its name."},
                "into": {"type": "string", "description": "The model to extend, by name or id."},
                "at": {"type": "string", "description": "A field group of the model (its alias) to attach the branch under. Leave out to attach to the model itself."},
                "property": {"type": "string", "description": "The ontology property (full URI) from the attach point's class to the branch's root class."},
                "because": {"type": "string", "description": "Why the model needs this branch, in a sentence."},
                "dry_run": {"type": "boolean", "description": "Check and say what would be added; write nothing."},
            }},
        }));
    }
    if session.memory.is_some() && session.extending_offered() {
        let tools = list["tools"].as_array_mut().unwrap();
        let branches = if session.grafting_offered() {
            "a published branch (`graft`), which is reusable and can be grafted into more than one model"
        } else {
            "a published branch (`graft`; this server offers none)"
        };
        tools.push(json!({
            "name": "extend",
            "description": format!("Add ONE field, or one field group, to a model, in YOUR memory layer, when what you have learnt fits no field the model has. ORDER OF PREFERENCE: first a field the model already has (`overview` lists the fields; `browse` describes them); then {branches}; only then `extend`, for a single node. Give \"into\" (the model), \"name\" (the field's label, e.g. \"Nickname\"), \"class\" (the ontology class of the new node) and \"property\" (the ontology property that runs from the node it goes under to the new node): both may be short (\"E41\", \"E41 Appellation\", \"P1\") or a full IRI. \"type\": text, number, date, duration (a length of time, with \"unit\": second, hour, day, month or year), relative-time (a position counted from a named moment, with \"unit\" and \"epoch\"), bool, link (with \"to\": the model or models it points at) or group (a field group: it holds no value, and later `extend` calls put fields under it with \"at\"); term (one term) or terms (several) of a vocabulary the knowledge base has, named with \"collection\" (its label or id; left out, the refusal lists them): `extend` makes no vocabulary and adds no term to one. \"many\": true where a record holds several. \"at\": the alias of the node to put it under, the model itself or a field group (`overview` \"map\" shows each model's groups with their classes); nest it where the ontology says it belongs, not flat on the model. Leave \"at\" out and the server finds the node the property and class are valid under: one is used and the answer says which; several are listed for you to choose from. \"because\": one sentence (at most {BECAUSE} characters) on why the model needs it. Everything is checked against the ontology and anything wrong is REFUSED with the reason, never adjusted: the refusal names the property's declared domain and range, the properties that would be valid there, and the nodes of the model under which this property and class would be valid. An alias the model already uses is refused. A value field added under a field group (and not \"many\") becomes one more field of that group's entries; under the model itself, or with \"many\", it is a field group of its own. An extension cannot be undone or changed. Then set the field with `remember`. \"dry_run\": true checks without writing.", BECAUSE = crate::memory::BECAUSE_CHARS),
            "inputSchema": {"type": "object", "additionalProperties": false, "required": ["into", "name", "class", "property", "type"], "properties": {
                "into": {"type": "string", "description": "The model to extend, by name or id."},
                "at": {"type": "string", "description": "The alias of the node to put the field under: the model's own (its root), or a field group. Leave out to let the server find the one valid node."},
                "name": {"type": "string", "description": "The field's label, e.g. \"Nickname\"."},
                "alias": {"type": "string", "description": "The field's alias (lower case, digits, '_'); made from the name when left out."},
                "class": {"type": "string", "description": "The ontology class of the new node: a full IRI or a short form (\"E41\", \"E41 Appellation\")."},
                "property": {"type": "string", "description": "The ontology property from the parent node to the new node: a full IRI or a short form (\"P1\", \"P1 is identified by\")."},
                "type": {"type": "string", "enum": ["text", "number", "date", "duration", "relative-time", "bool", "link", "term", "terms", "group"], "description": "What it holds. duration: a length of time (give \"unit\"). relative-time: a position counted from a named moment (give \"unit\" and \"epoch\"). term / terms: one / several terms of a vocabulary (give \"collection\"). group: a field group, holding no value itself."},
                "unit": {"type": "string", "enum": ["second", "hour", "day", "month", "year"], "description": "duration / relative-time: what its values are whole numbers of. Values are written as ISO 8601 durations (P3D, PT8H30M)."},
                "epoch": {"type": "string", "description": "relative-time: the named moment its values are counted from (for example \"setting-out\")."},
                "collection": {"type": "string", "description": "For term / terms: the vocabulary (collection) the terms are taken from, by label or id."},
                "to": {"description": "For a link: the model, or the models, it points at.", "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
                "many": {"type": "boolean", "description": "Whether a record (or an entry of the parent group) holds several."},
                "because": {"type": "string", "description": "Why the model needs this field, in a sentence."},
                "dry_run": {"type": "boolean", "description": "Check and say what would be added; write nothing."},
            }},
        }));
    }
    list
}

/// Run one tool on a session that may be written to: `remember` (present only
/// with a memory directory), or any read tool as [`call`] runs it.
pub fn call_mut(session: &mut Session, name: &str, args: Value) -> Result<Value, String> {
    if name == "graft" {
        if session.memory.is_none() || session.branches.is_none() {
            return Err("unknown tool 'graft': this server was started without a memory directory and a branch library (--memory, --branches)".into());
        }
        let req: crate::branch::GraftRequest =
            serde_json::from_value(if args.is_null() { json!({}) } else { args })
                .map_err(|e| format!("bad arguments for `graft`: {e}"))?;
        return crate::branch::graft(session, &req);
    }
    if name == "extend" {
        if session.memory.is_none() || session.ontology.is_none() {
            return Err("unknown tool 'extend': this server was started without a memory directory and the ontology (--memory, --ontology)".into());
        }
        let req: crate::extend::ExtendRequest =
            serde_json::from_value(if args.is_null() { json!({}) } else { args })
                .map_err(|e| format!("bad arguments for `extend`: {e}"))?;
        return crate::extend::extend(session, &req);
    }
    if name != "remember" {
        return call(session, name, args);
    }
    if session.memory.is_none() {
        return Err("unknown tool 'remember': this server was started without a memory directory and is read-only".into());
    }
    let req: crate::memory::RememberRequest =
        serde_json::from_value(if args.is_null() { json!({}) } else { args })
            .map_err(|e| format!("bad arguments for `remember`: {e}"))?;
    crate::memory::remember(session, &req)
}

/// `tools/list`. `ontology` as for [`instructions`]: without it the guess
/// schema has no `class` / `domain_class` / `property` and nothing mentions them.
pub fn tool_list(ontology: bool) -> Value {
    let slot_schema = |what: &str| slot_schema(what, ontology);
    let where_doc = "Filter tree. One of: \
{\"concept\": {\"path\": FIELD, \"value\": CONCEPT, \"op\": \"descendant_or_self_of\"|\"is\"}} (default: narrower terms included); \
{\"range\": {\"path\": FIELD, \"from\": \"1850\", \"to\": \"1900-12-31\"}} (dates or numbers; either end optional; or {\"path\": FIELD, \"in\": \"1850\"} for one value. A date is the days it covers, YYYY, YYYY-MM or YYYY-MM-DD: a record matches when its date OVERLAPS the range, so one dated only \"1850\" matches a range inside 1850); \
{\"before\": {\"path\": FIELD, \"value\": \"1850\"}}, {\"after\": {\"path\": FIELD, \"value\": \"1850\"}} (the whole of the record's date lies before the value begins / after it ends; for a number, smaller / larger); \
{\"text\": {\"query\": \"words\"}} (all the words; a list of strings matches ANY of them); \
{\"has_link\": {\"path\": FIELD, \"target\": RECORD_ID?}}; \
{\"missing\": {\"path\": FIELD}}, {\"has_value\": {\"path\": FIELD}} (no value / some value on the field, whatever its type: 'no colour recorded'); \
{\"on_link\": {\"path\": FIELD, \"model\": MODEL?, \"where\": FILTER}} (records linking to records that match); \
{\"on_backlink\": {\"path\": FIELD_OF_OTHER_MODEL, \"model\": OTHER_MODEL, \"where\": FILTER}} (records linked FROM records that match); \
{\"backlink\": {\"target\": RECORD_ID}}; {\"resource\": {\"ids\": [..]}}; \
{\"bbox\": {\"path\": FIELD, \"min_lng\":…, \"min_lat\":…, \"max_lng\":…, \"max_lat\":…}}; \
{\"on_tile\": [FILTER, …]} (all on the same sub-record); \
{\"all\": [..]}, {\"any\": [..]}, {\"not\": FILTER}. \
FIELD, MODEL and CONCEPT are each an exact id/alias string or a guess object {\"guess\": \"name\" | [\"name\", \"other name\"], \"under\": \"broader term\"}.";
    let where_doc = if ontology {
        format!(
            "{where_doc} A field guess may add \"class\" (required) and \"property\" (evidence)."
        )
    } else {
        where_doc.to_string()
    };
    let (overview_classes, browse_classes) = if ontology {
        (" ontology classes", " ontology class/property,")
    } else {
        ("", "")
    };
    let overview_map = if ontology {
        " \"map\" is the short structural summary to keep in mind: per model its class, its classed field groups, and its links by ontology property."
    } else {
        " \"map\" is the short structural summary to keep in mind: per model, its links to other models."
    };
    json!({"tools": [
        {
            "name": "overview",
            "description": format!("Start here, once. Lists the kinds of record (models) with their names, ids,{overview_classes} and record counts; the links between models with link counts; the vocabularies with sizes; whether full-text search is available; and \"source\" in full.{overview_map} A model's \"dates_not_indexed\" lists date fields some of whose values no date condition can match. Reads no records."),
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false}
        },
        {
            "name": "query",
            "description": "Find records. Any model, field or vocabulary term may be a guess ({\"guess\": …}) instead of an id; the server resolves guesses and either runs the query or returns the slots that need your choice (\"needs_choice\", each with candidates: id, label, path, records). It never picks between equal matches. On success: \"count\" (the true total), \"results\" (one page: id and name, and \"qualified\" where the record's value on a date field of the query is marked approximate or uncertain), \"resolved_as\" (the query with real ids, to check and reuse; a resolved term gives its \"records\", its \"broader\" term with THAT term's count, and how many \"narrower\" terms it has: check whether you meant the one term or its family; for a guess given as a list each slot says which name was \"used\", which have \"no_match\" and which would alone have meant something else, \"other_match\"), optional \"facets\". An empty result carries \"empty\": the count each condition matches on its own, and for a term with no records the nearest broader term that has some.",
            "inputSchema": {"type": "object", "properties": {
                "model": slot_schema("The kind of record to find"),
                "where": {"type": "object", "description": where_doc},
                "text": {"description": "Shorthand: records containing all these words (needs a text index; see overview); a list matches ANY of its entries.", "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
                "facets": {"type": "array", "description": "Breakdowns of the matching records: {\"concept\": {\"field\": FIELD, \"limit\": 20, \"rollup\": true|false, \"under\": CONCEPT?}} (rollup true, the default where the vocabulary has a hierarchy, counts a record under its term AND every broader term, so the top terms lead; rollup false counts it under exactly the term it carries: use that for 'the most common values'; each facet answer says which in \"counts\"), {\"ordered\": {\"field\": FIELD, \"boundaries\": [\"1800\", \"1900\"]}} (on a date field a record counts in every range its date overlaps, and the answer says so in \"spans\"), {\"link\": {\"field\": FIELD}}, or \"model\". Buckets come largest count first, equal counts in id order; a list cut between values of EQUAL count says so in \"tie_at_limit\" (how many share that count): which of them are listed is then arbitrary, and there may be no 'top N'.", "items": {}},
                "limit": {"type": "integer", "minimum": 0, "maximum": MAX_LIMIT, "description": format!("Rows to return (default {DEFAULT_LIMIT}). 0 = count only.")},
                "offset": {"type": "integer", "minimum": 0, "description": "Rows to skip, for the next page."},
                "count_only": {"type": "boolean", "description": "Return only the count (and facets)."}
            }, "required": ["model"], "additionalProperties": false}
        },
        {
            "name": "browse",
            "description": format!("Walk the schema or a vocabulary one level at a time. {{\"model\": M}} lists that model's fields (alias, datatype, which filter it takes,{browse_classes} link targets, and for concept fields the size of its vocabulary). {{\"model\": M, \"field\": F}} lists the top terms of that field's vocabulary with record counts; add \"concept\": C for the terms directly beneath C. {{\"concept\": C}} alone lists what is beneath C in the whole vocabulary. Counts are roll-ups: records carrying the term or anything narrower. Or give \"describe\": free text, to list what is NEAREST it instead of walking: with \"model\" and \"field\" the nearest terms of that field's vocabulary, with \"model\" its nearest fields, alone the nearest terms and fields anywhere. Each entry says what found it (\"match\")."),
            "inputSchema": {"type": "object", "properties": {
                "model": slot_ref("The model"),
                "field": slot_ref("A concept field of the model"),
                "concept": slot_ref("The term whose narrower terms to list"),
                "describe": {"type": "string", "description": "Free text describing what you are looking for (a meaning, not necessarily a name). Lists the nearest terms or fields; resolves nothing."},
                "limit": {"type": "integer", "minimum": 1, "maximum": MAX_PAGE, "description": format!("Entries per page (default {DEFAULT_PAGE}).")},
                "offset": {"type": "integer", "minimum": 0}
            }, "additionalProperties": false}
        },
        {
            "name": "get",
            "description": "Read one record by id (from `query` or `find`). Give \"fields\" (aliases or guesses) to read only those; without it the whole record is returned, which can be large. A linked record is shown as {\"id\", \"name\"}.",
            "inputSchema": {"type": "object", "properties": {
                "id": {"type": "string", "description": "The record id (the bare id, or a URL ending in it)."},
                "fields": {"type": "array", "description": "Field aliases (or guess objects) to return.", "items": slot_ref("A field")}
            }, "required": ["id"], "additionalProperties": false}
        },
        {
            "name": "find",
            "description": format!("Find records by NAME, across every kind of record, when you do not know the kind or have no filter: a name, a fragment, or a way of referring to something (\"Brannoc\", \"the innkeeper\", \"that ruined tower\"). Returns \"status\" and \"candidates\" (id, name, model), best first, each saying what found it in \"match\": \"name\" (the record's name; \"exact\" when it is the name word for word), \"name-part\" (its name only shares a word with what you said), \"alias\" (another name it has, given in \"matched\"), \"concept\" (it carries a vocabulary term the words name: \"matched\" is the term, \"field\" where), \"description\" or \"text\" (the words occur in its description / its text). \"status\" is \"unique\" only when exactly one record's name or alias is what you said, word for word (a near spelling is a candidate, never the answer); \"candidates\" means choose (nothing was chosen for you); \"unmatched\" means nothing was found, which is not proof that nothing exists. \"related_by_meaning\", when present, lists records that carry a term NEAR your words by meaning (\"match\": \"concept-vector\"): they are not matches for the name and never change \"status\". Lists at most {MAX_FOUND}; \"more\" counts the rest.", MAX_FOUND = crate::entity::MAX_FOUND),
            "inputSchema": {"type": "object", "properties": {
                "name": {"description": "The name or fragment as you would say it; a list gives alternative names for the ONE thing meant.",
                         "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
                "model": slot_ref("Only records of this model"),
                "near": {"type": "string", "description": "A record id (or exact name) the thing you mean is connected to, such as the place you are in: candidates one link from it are marked \"near\" and listed first. It orders the list; it never makes an answer \"unique\"."},
                "limit": {"type": "integer", "minimum": 1, "maximum": crate::entity::MAX_FOUND, "description": format!("Candidates to list (default {}).", crate::entity::DEFAULT_FOUND)}
            }, "required": ["name"], "additionalProperties": false}
        },
        {
            "name": "scene",
            "description": format!("Everything worth knowing about a few records, in ONE bounded answer (use it instead of a `get` and several `query` calls per record). \"about\": record ids, or names (a name is used only if `find` would call it \"unique\", and the record then says so in \"found_by\"; otherwise it comes back under \"unresolved\" with its candidates and NOTHING is packed for it: choose an id and call again). Per record: \"fields\" (its own values); \"groups\" (a repeated field group, each entry kept whole: a tie's kind beside whom it is with); \"links\" (what it points at, by field, each target with id, name and model; \"unreadable\" marks a record these layers do not let you read, known by id only); \"linked_from\" (what points at it, by the other model's field). Across them \"timeline\": every dated value of those records and of the EVENTS one link away (other linked records keep their dates: \"timeline_skipped_non_events\" counts them), oldest first, each saying how it is tied to the record in \"link\" (\"A —field→ this\" or \"this —field→ A\"; being on the timeline of a record does not mean the record took part). \"before\" / \"after\" / \"in\" (YYYY, YYYY-MM or YYYY-MM-DD) keep only the entries wholly before / wholly after / overlapping that date, as `query` reads dates; \"window.outside\" counts the entries left out, and \"window.straddling\" names those that reach across the boundary (began before a \"before\" date but did not end before it, as a date with an open end never does): they are NOT in the timeline, so read them before saying nothing else happened. \"undated\" lists values that could not be read as dates: they are in no order and match no window, and while there are any \"complete\" is false. \"hops\": 2 adds \"nearby\": the linked records with their own links. The answer is cut to \"budget\" characters (default {DEFAULT}, at most {MAX}; \"source\" not counted): \"complete\" is false when ANYTHING was left out, could not be read or could not be placed in order; a shortened list says \"more\" (\"groups_more\" for groups), and \"truncated\" counts what was cut (the oldest timeline entries go first) or never read. Then raise the budget, ask about fewer records, or `get` one record for all it holds. At most {N} records per call.", DEFAULT = crate::scene::DEFAULT_BUDGET, MAX = crate::scene::MAX_BUDGET, N = crate::scene::MAX_ENTITIES),
            "inputSchema": {"type": "object", "properties": {
                "about": {"description": "Record ids or names; one or a list.",
                          "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}}]},
                "budget": {"type": "integer", "minimum": crate::scene::MIN_BUDGET, "maximum": crate::scene::MAX_BUDGET, "description": "Most characters the answer may have (about four per token)."},
                "hops": {"type": "integer", "minimum": 1, "maximum": 2, "description": "1 (default): the records and their links. 2: also the linked records' own links."},
                "before": {"type": "string", "description": "Timeline: only entries whose whole date lies before this date begins."},
                "after": {"type": "string", "description": "Timeline: only entries whose whole date lies after this date ends."},
                "in": {"type": "string", "description": "Timeline: only entries whose date overlaps this date."}
            }, "required": ["about"], "additionalProperties": false}
        }
    ]})
}

/// Run one tool. `Err` is a refusal or a bad request, shown to the caller as
/// an error result.
pub fn call(session: &Session, name: &str, args: Value) -> Result<Value, String> {
    let args = if args.is_null() { json!({}) } else { args };
    match name {
        "overview" => overview(session),
        "query" => {
            let req: QueryRequest = serde_json::from_value(args)
                .map_err(|e| format!("bad arguments for `query`: {e}"))?;
            query(session, &req)
        }
        "browse" => {
            let req: BrowseRequest = serde_json::from_value(args)
                .map_err(|e| format!("bad arguments for `browse`: {e}"))?;
            browse(session, &req)
        }
        "get" => {
            // A bare id, or a `query` result row, in place of {"id": …}.
            let args = match args {
                Value::String(id) => json!({"id": id}),
                mut other => {
                    if let Some(inner) = other.get("id").and_then(|i| i.get("id")).cloned() {
                        other["id"] = inner;
                    }
                    other
                }
            };
            let req: GetRequest = serde_json::from_value(args)
                .map_err(|e| format!("bad arguments for `get`: {e}"))?;
            get(session, &req)
        }
        "find" => {
            // A bare name in place of {"name": …}.
            let args = match args {
                Value::String(name) => json!({"name": name}),
                other => other,
            };
            let req: crate::entity::FindRequest = serde_json::from_value(args)
                .map_err(|e| format!("bad arguments for `find`: {e}"))?;
            crate::entity::find(session, &req)
        }
        "scene" => {
            let args = match args {
                Value::String(about) => json!({"about": about}),
                other => other,
            };
            let req: crate::scene::SceneRequest = serde_json::from_value(args)
                .map_err(|e| format!("bad arguments for `scene`: {e}"))?;
            crate::scene::scene(session, &req)
        }
        other => Err(format!(
            "unknown tool '{other}'; the tools are overview, query, browse, get, find, scene"
        )),
    }
}

// ---------------------------------------------------------------- overview

fn overview(s: &Session) -> Result<Value, String> {
    let models: Vec<Value> = s
        .models
        .iter()
        .enumerate()
        // A model a layer's tier excludes is not described (`source.excluded_models`).
        .filter(|(i, _)| s.denied_model(*i).is_none())
        .map(|(_, m)| {
            let mut o = Map::new();
            o.insert("name".into(), json!(m.name));
            o.insert("id".into(), json!(m.graph_id));
            if m.slug != m.name {
                o.insert("slug".into(), json!(m.slug));
            }
            if !m.classes.is_empty() {
                o.insert("classes".into(), json!(m.classes));
            }
            if let Some(n) = m.records {
                o.insert("records".into(), json!(n));
            }
            o.insert("fields".into(), json!(m.fields.len()));
            // Dated fields some of whose values the ordered store does not hold.
            let dates: Vec<Value> = m
                .fields
                .iter()
                .filter_map(|f| {
                    let c = s.reader.date_coverage_of(&f.node_id).filter(|c| c.unindexed > 0)?;
                    // The manifests' figures are per layer, added up. On a
                    // stack: count the composed values instead; where that
                    // cannot be done, say that the figures are upper bounds.
                    let composed = match (s.reader.layer_count() > 1, f.nodegroup.as_deref()) {
                        (true, Some(ng)) => s.reader.composed_date_values(ng, &f.node_id).ok().flatten(),
                        _ => None,
                    };
                    let (values, unindexed, caveat) = match composed {
                        Some((values, indexed)) => (values, values.saturating_sub(indexed), ""),
                        None if s.reader.layer_count() > 1 => (
                            c.values,
                            c.unindexed,
                            " (added up over the layers: a value held by more than one layer is counted in each, so both figures are upper bounds)",
                        ),
                        None => (c.values, c.unindexed, ""),
                    };
                    if unindexed == 0 {
                        return None;
                    }
                    Some(json!({
                        "field": f.reference,
                        "values": values,
                        "not_indexed": unindexed,
                        "note": format!(
                            "{unindexed} of {values} dated values are not indexed{caveat}: {}",
                            ros_madair_handlers::unreadable_dates_why(&c.datatype)
                        ),
                        "examples": c.examples,
                    }))
                })
                .collect();
            if !dates.is_empty() {
                o.insert("dates_not_indexed".into(), Value::Array(dates));
            }
            Value::Object(o)
        })
        .collect();
    let (known, rows) = match s.reader.relationships(None, None, None) {
        SummaryAnswer::Known(r) => (true, r),
        SummaryAnswer::Unknown { partial } => (false, partial),
    };
    // One line per (field, target model). One layer: its summary. A stack: the
    // links as the layers COMPOSE (each once), not the per-layer summaries
    // added up, which count a link once per layer that holds it.
    let mut links: Vec<(String, String, Option<String>, u64)> = Vec::new();
    let composed = if s.reader.layer_count() > 1 {
        s.reader.composed_link_counts().map_err(|e| e.to_string())?
    } else {
        None
    };
    let links_composed = composed.is_some();
    match composed {
        Some(counted) => {
            for (node, tgt, n) in counted {
                // Only a field of a model the server has and may read (the
                // tier's cut is by absence: a field it excludes is not listed
                // even where a fuller layer of the stack holds its links).
                let owner = s.models.iter().enumerate().find(|(m, model)| {
                    s.denied_model(*m).is_none()
                        && model
                            .fields
                            .iter()
                            .any(|f| f.node_id == node && s.denied(f).is_none())
                });
                let Some((_, model)) = owner else { continue };
                match links.iter_mut().find(|l| l.0 == node && l.2 == tgt) {
                    Some(l) => l.3 += n,
                    None => links.push((node, model.graph_id.clone(), tgt, n)),
                }
            }
        }
        None => {
            for r in &rows {
                match links
                    .iter_mut()
                    .find(|l| l.0 == r.src_node && l.2 == r.tgt_graph)
                {
                    Some(l) => l.3 += r.edge_count,
                    None => links.push((
                        r.src_node.clone(),
                        r.src_graph.clone(),
                        r.tgt_graph.clone(),
                        r.edge_count,
                    )),
                }
            }
        }
    }
    let stacked = s.reader.layer_count() > 1;
    let name_of = |g: &str| {
        s.model_index(g)
            .map(|m| s.models[m].name.clone())
            .unwrap_or_else(|| g.to_string())
    };
    let relationships: Vec<Value> = links
        .iter()
        .map(|(node, src, tgt, n)| {
            let field = s
                .model_index(src)
                .and_then(|m| s.models[m].fields.iter().find(|f| f.node_id == *node));
            let mut o = Map::new();
            o.insert("from".into(), json!(name_of(src)));
            o.insert(
                "field".into(),
                json!(field
                    .map(|f| f.reference.clone())
                    .unwrap_or_else(|| node.clone())),
            );
            if let Some(p) = field.and_then(|f| f.properties.first()) {
                o.insert("property".into(), json!(p));
            }
            o.insert(
                "to".into(),
                json!(tgt
                    .as_deref()
                    .map(name_of)
                    .unwrap_or_else(|| "(records not in this layer)".into())),
            );
            o.insert("links".into(), json!(n));
            Value::Object(o)
        })
        .collect();
    let vocab = s.vocab()?;
    let vocabularies = if vocab.has_collections {
        json!(vocab
            .collections
            .iter()
            .map(|(id, (label, n))| json!({"id": id, "label": label, "concepts": n}))
            .collect::<Vec<_>>())
    } else if vocab.concepts.is_empty() {
        json!({"concepts": 0, "note": "these layers carry no vocabulary; a concept field's terms are known by id only (see `browse` for a field's terms)"})
    } else {
        json!({"concepts": vocab.concepts.len(), "note": "this head does not group concepts into vocabularies; `browse` a model's concept field to see the terms it uses"})
    };
    let mut out = json!({
        "models": models,
        "relationships": relationships,
        "vocabularies": vocabularies,
        "text_search": s.reader.has_text_index(),
    });
    if !s.has_ontology() {
        out["ontology"] = json!("none: the models carry no ontology classes or properties, so \"class\", \"domain_class\" and \"property\" in a guess have nothing to match; guess by name");
    }
    if !known && !links_composed {
        out["relationships_note"] = json!("some layers carry no relationship summary: the list and the record counts are incomplete");
    } else if stacked && !links_composed {
        out["relationships_note"] = json!("link counts are added up over the layers (these layers cannot be counted together): a link held by more than one layer is counted in each");
    }
    if stacked {
        out["counts"] = json!(
            "of the layers composed: a record or link held by more than one layer is counted once"
        );
    }
    out["map"] = crate::map::map(s);
    out["semantic"] = s.semantic.status_json();
    if let Some(languages) = s.base_form_hint() {
        // Why the instructions ask for dictionary forms: what the head's
        // labels and (a sample of) its strings are tagged with.
        let mut l = s.lang_profile().to_json();
        l["base_form_hint"] = json!(languages);
        out["languages"] = l;
    }
    if let Some(mem) = &s.memory {
        let records: HashSet<&str> = mem
            .facts()
            .iter()
            .filter(|f| f.header.created)
            .map(|f| f.resource_id.as_str())
            .collect();
        // Per field, what `remember` would refuse: listed once, here.
        let not_writable: Vec<String> = s
            .models
            .iter()
            .enumerate()
            .filter(|(i, _)| s.denied_model(*i).is_none())
            .flat_map(|(_, model)| model.fields.iter().map(move |f| (model, f)))
            .filter(|(_, f)| {
                f.datatype != "semantic"
                    && s.denied(f).is_none()
                    && crate::memory::unwritable(&f.datatype).is_some()
            })
            .map(|(model, f)| format!("{}.{} ({})", model.name, f.reference, f.datatype))
            .collect();
        let mut m = json!({
            "facts": mem.told().count(),
            "records": records.len(),
            "writable": if not_writable.is_empty() {
                json!("every field of every model")
            } else {
                json!({"every_field_except": not_writable, "why": "`browse` on the model says why, per field"})
            },
            "note": "your own layer over the base (`remember`). The record counts above include what you remembered; answers mark it \"remembered\".",
        });
        if !mem.signed() {
            m["unsigned"] = json!("the memory layer is not signed (no --memory-key)");
        }
        if let Some(cap) = crate::memory::TextCap::of(s) {
            m["text_cap"] = cap.to_json();
        }
        if s.memory_fields {
            m["fields"] = crate::memory::field_list(s);
        }
        if let Some(library) = &s.branches {
            m["branches"] = library.overview_json(s.memory_fields);
        } else if let Some(checked) = &s.ontology {
            // No library: the base against the ontology is said here.
            m["base_ontology"] = checked.base.overview_json();
            if !checked.base.agrees() {
                m["extending"] = json!("NOT OFFERED: the models this server reads disagree with the ontology it was given (--ontology), so that ontology is not taken to be the one the base was built against, and no field is added on the strength of it.");
            }
        }
        if mem.extensions().next().is_some() {
            // The single nodes this layer added (`extend`): in a model's
            // field list above they read like any other field.
            m["extended"] = Value::Array(
                mem.extensions()
                    .filter_map(|x| {
                        let model = s.model_index(&x.graph_id).filter(|i| s.denied_model(*i).is_none())?;
                        let mut o = json!({"field": x.alias, "into": s.models[model].name, "at": x.at_alias.clone().unwrap_or_else(|| x.at_node.clone()), "class": x.class, "property": x.property, "when": crate::memory::iso_utc(x.at)});
                        if let Some(b) = &x.because {
                            o["because"] = json!(b);
                        }
                        Some(o)
                    })
                    .collect(),
            );
        }
        if mem.grafts().next().is_some() {
            // What this layer added to the models: in a model's field list
            // above the grafted fields read like any other.
            m["grafted"] = Value::Array(
                mem.grafts()
                    .filter_map(|g| {
                        let model = s.model_index(&g.graph_id).filter(|i| s.denied_model(*i).is_none())?;
                        let mut o = json!({"branch": g.branch, "into": s.models[model].name, "at": g.at_alias.clone().unwrap_or_else(|| g.at_node.clone()), "property": g.property, "when": crate::memory::iso_utc(g.at)});
                        if let Some(b) = &g.because {
                            o["because"] = json!(b);
                        }
                        Some(o)
                    })
                    .collect(),
            );
        }
        out["memory"] = m;
    }
    out["source"] = s.source(s.reader.has_text_index());
    // Only here, and only when there is something to say: what the layers
    // hold that the model graphs in use cannot show (`crate::branch`).
    if let Some(gaps) = s.schema_gaps() {
        out["source"]["schema_not_in_use"] = gaps;
    }
    // Likewise: what the memory added that no longer fits models that have
    // changed since (`crate::drift`).
    if let Some(drift) = s.schema_drift() {
        out["source"]["schema_drift"] = drift;
    }
    // Only here, and only when there is something to say: where two layers
    // write one field group of the same record.
    if let Some(report) = s.multi_writer_report()? {
        out["source"]["multi_writer"] = report;
        // What "more than one writer" means depends on how the upper layers
        // declared they compose (`manifest.compose`).
        let contributing: Vec<usize> = s
            .reader
            .layer_compose()
            .iter()
            .enumerate()
            .skip(1)
            .filter(|(_, c)| c.contributes())
            .map(|(i, _)| i)
            .collect();
        out["source"]["multi_writer"]["means"] = if contributing.is_empty() {
            json!("more than one layer holds these field groups of the same records (per model: how many groups, and the most records any one is doubly held for). The upper layer's values are the ones seen: it replaces the lower layer's whole group")
        } else {
            out["source"]["multi_writer"]["contributing_layers"] = json!(contributing);
            json!("more than one layer holds these field groups of the same records (per model: how many groups, and the most records any one is doubly held for). A layer in contributing_layers adds its entries to those below (replacing only an entry it restates); any other upper layer replaces the lower layers' whole group")
        };
    }
    Ok(out)
}

// ---------------------------------------------------------------- query

fn log_json(log: &Log, out: &mut Map<String, Value>) {
    if !log.notes.is_empty() {
        out.insert("notes".into(), json!(log.notes));
    }
}

pub(crate) fn choices(s: &Session, log: &Log) -> Value {
    let mut out = Map::new();
    out.insert("status".into(), json!("needs_choice"));
    out.insert(
        "needs_choice".into(),
        Value::Array(log.pending.iter().map(|p| p.to_json()).collect()),
    );
    if !log.resolved.is_empty() {
        out.insert("resolved_so_far".into(), Value::Array(log.resolved_json()));
    }
    out.insert(
        "next".into(),
        json!("nothing was run. For each slot pick a candidate and call again with its id in place of the guess (or refine the guess)."),
    );
    if log
        .pending
        .iter()
        .any(|p| p.status == crate::slots::SlotStatus::Unmatched)
        && s.base_form_hint().is_some()
    {
        out.insert("base_form".into(), json!(crate::lang::UNMATCHED_NOTE));
    }
    log_json(log, &mut out);
    // Whether the candidates above were ranked by meaning as well as spelling.
    out.insert("semantic".into(), s.semantic.status_json());
    out.insert("source".into(), s.source(log.text_used));
    Value::Object(out)
}

fn resolved_as(plan: &Plan, log: &Log) -> Value {
    let mut q = serde_json::to_value(&plan.query).unwrap_or(Value::Null);
    if let Some(o) = q.as_object_mut() {
        o.remove("measures");
        o.remove("limit");
        if !log.resolved.is_empty() {
            o.insert("slots".into(), Value::Array(log.resolved_json()));
        }
        if !log.names.is_empty() {
            o.insert("names".into(), Value::Object(log.names.clone()));
        }
    }
    q
}

/// The concept field a condition names, among the plan's models.
fn concept_field(s: &Session, models: &[usize], alias: &str) -> Vec<(usize, usize)> {
    models
        .iter()
        .filter_map(|&m| {
            s.models[m]
                .fields
                .iter()
                .position(|f| f.alias == alias || f.path == alias)
                .map(|f| (m, f))
        })
        .collect()
}

/// Why a result is empty: each top-level condition counted on its own, and for
/// a concept with no records the nearest broader concept that has some.
fn explain_empty(s: &Session, plan: &Plan) -> Result<Value, String> {
    let m = plan.models[0];
    let (graph, linked) = s.graphs_around(m);
    let count = |w: Option<Expr>| -> Result<usize, String> {
        let q = Query {
            model: plan.query.model.clone(),
            r#where: w,
            measures: vec![Measure::CountRecords],
            limit: None,
        };
        s.reader
            .count_records_linked_expanding(&q, graph, &linked, &s.registry, &s.expansion)
            .map_err(|e| e.to_string())
    };
    let total = count(None)?;
    let conditions: Vec<Expr> = match &plan.query.r#where {
        Some(Expr::All(parts)) => parts.clone(),
        Some(other) => vec![other.clone()],
        None => Vec::new(),
    };
    let mut rows = Vec::new();
    for c in conditions {
        let n = count(Some(c.clone()))?;
        let mut row = json!({"condition": c, "count": n});
        if n == 0 {
            if let Expr::Concept { path, value, .. } = &c {
                let fields = concept_field(s, &plan.models, path);
                if !fields.is_empty() {
                    let scope = s.scope(&fields)?;
                    match scope.index.position(value) {
                        Some(i) => {
                            let broader = scope
                                .index
                                .ancestors(i)
                                .iter()
                                .map(|a| a.item as usize)
                                .find(|&a| scope.index.item(a).selectable && scope.records[a] > 0);
                            match broader {
                                Some(a) => {
                                    row["broader"] = json!({
                                        "id": scope.index.item(a).id,
                                        "label": scope.index.label(a),
                                        "records": scope.records[a],
                                    });
                                }
                                None => {
                                    row["note"] = json!("no record of this model carries this term or any broader one on this field");
                                }
                            }
                        }
                        None => {
                            row["note"] = json!("this term is not in the field's vocabulary (neither declared for it nor used by any record)");
                        }
                    }
                }
            }
        }
        rows.push(row);
    }
    let mut out = json!({"model_records": total, "conditions": rows});
    if total == 0 {
        out["note"] = json!("this model has no records in these layers");
    } else if rows_all_positive(&out) {
        out["note"] = json!(
            "each condition matches some records, but no record matches all of them together"
        );
    }
    Ok(out)
}

fn rows_all_positive(v: &Value) -> bool {
    v["conditions"].as_array().is_some_and(|rows| {
        rows.len() > 1 && rows.iter().all(|r| r["count"].as_u64().unwrap_or(0) > 0)
    })
}

fn facets_json(s: &Session, plan: &Plan, req: &QueryRequest) -> Result<Value, String> {
    let m = plan.models[0];
    let (graph, linked) = s.graphs_around(m);
    // One bucket more than asked for, so that a cut that falls between two
    // equal counts can be seen (and only then counted).
    let wider: Vec<FacetSpec> = plan
        .facets
        .iter()
        .cloned()
        .map(|mut spec| {
            if let FacetSpec::Concept { limit: Some(n), .. }
            | FacetSpec::Link { limit: Some(n), .. } = &mut spec
            {
                *n = n.saturating_add(1);
            }
            spec
        })
        .collect();
    let mut res = s
        .reader
        .facet_counts_linked_expanding(
            &plan.query,
            graph,
            &linked,
            &s.registry,
            &s.expansion,
            &wider,
        )
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for ((spec, result), asked) in plan
        .facets
        .iter()
        .zip(res.facets.iter_mut())
        .zip(&req.facets)
    {
        let mut o = Map::new();
        // Cut back to what was asked; `tie` = the count on both sides of the cut.
        let mut tie: Option<u64> = None;
        if let FacetSpec::Concept { limit: Some(n), .. } | FacetSpec::Link { limit: Some(n), .. } =
            spec
        {
            let n = *n as usize;
            if result.buckets.len() > n {
                if n > 0 && result.buckets[n].count == result.buckets[n - 1].count {
                    tie = Some(result.buckets[n].count);
                }
                result.buckets.truncate(n);
            }
        }
        let result = &*result;
        let field = match spec {
            FacetSpec::Concept { field, .. }
            | FacetSpec::Ordered { field, .. }
            | FacetSpec::Link { field, .. } => Some(field.to_string()),
            FacetSpec::Model => None,
        };
        o.insert(
            "facet".into(),
            json!(field.unwrap_or_else(|| "model".into())),
        );
        if let FacetSpec::Concept { rollup, .. } = spec {
            o.insert(
                "counts".into(),
                json!(if *rollup {
                    "rollup: a record counts under its term and every broader term (\"rollup\": false for own values only)"
                } else if matches!(asked, GFacet::Concept { rollup: Some(true), .. }) {
                    "own: records carrying exactly this term (a roll-up was asked for, but these layers carry no hierarchy)"
                } else {
                    "own: records carrying exactly this term"
                }),
            );
        }
        let link_ids: Vec<String> = result
            .buckets
            .iter()
            .filter_map(|b| match &b.key {
                FacetKey::Resource(id) => Some(id.clone()),
                _ => None,
            })
            .collect();
        let mut names = if link_ids.is_empty() {
            HashMap::new()
        } else {
            s.reader.descriptors(&link_ids).map_err(|e| e.to_string())?
        };
        s.withhold_excluded_names(&mut names)?;
        let raw_bounds: Vec<String> = match asked {
            GFacet::Ordered { boundaries, .. } => boundaries.iter().map(Scalar::raw).collect(),
            _ => Vec::new(),
        };
        let buckets: Vec<Value> = result
            .buckets
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let mut e = Map::new();
                match &b.key {
                    FacetKey::Concept(id) => {
                        e.insert("id".into(), json!(id));
                        if let Some(l) = &b.label {
                            e.insert("label".into(), json!(l));
                        }
                    }
                    FacetKey::Range { .. } => {
                        if i > 0 {
                            if let Some(lo) = raw_bounds.get(i - 1) {
                                e.insert("from".into(), json!(lo));
                            }
                        }
                        if let Some(hi) = raw_bounds.get(i) {
                            e.insert("before".into(), json!(hi));
                        }
                    }
                    FacetKey::Resource(id) => {
                        e.insert("id".into(), json!(id));
                        if let Some(n) = names.get(id) {
                            e.insert("name".into(), json!(n));
                        }
                    }
                    FacetKey::Model(id) => {
                        e.insert("id".into(), json!(id));
                        if let Some(m) = s.model_index(id) {
                            e.insert("name".into(), json!(s.models[m].name));
                        }
                    }
                }
                e.insert("count".into(), json!(b.count));
                Value::Object(e)
            })
            .collect();
        let more = result
            .bucket_count
            .saturating_sub(result.buckets.len() as u64);
        o.insert("buckets".into(), Value::Array(buckets));
        if more > 0 {
            o.insert("more".into(), json!(more));
            if matches!(spec, FacetSpec::Concept { .. } | FacetSpec::Link { .. }) {
                o.insert(
                    "order".into(),
                    json!("count, largest first; equal counts by id"),
                );
            }
        }
        if let Some(count) = tie {
            // The cut falls INSIDE a run of equal counts: which of the tied
            // values are listed is an accident of their ids, not a ranking.
            let all = match spec {
                FacetSpec::Concept {
                    field,
                    rollup,
                    under,
                    ..
                } => FacetSpec::Concept {
                    field: field.clone(),
                    limit: None,
                    rollup: *rollup,
                    under: under.clone(),
                },
                FacetSpec::Link { field, .. } => FacetSpec::Link {
                    field: field.clone(),
                    limit: None,
                },
                other => other.clone(),
            };
            let full = s
                .reader
                .facet_counts_linked_expanding(
                    &plan.query,
                    graph,
                    &linked,
                    &s.registry,
                    &s.expansion,
                    &[all],
                )
                .map_err(|e| e.to_string())?;
            let tied = full
                .facets
                .first()
                .map_or(0, |f| f.buckets.iter().filter(|b| b.count == count).count());
            let shown = result.buckets.iter().filter(|b| b.count == count).count();
            let higher = result.buckets.len() - shown;
            o.insert(
                "tie_at_limit".into(),
                json!({
                    "count": count,
                    "tied": tied,
                    "shown": shown,
                    "distinct": result.bucket_count,
                    "note": format!(
                        "the list is cut inside a tie: {tied} values each have {count} record(s) and only {shown} of them are listed (by id, not by rank){}",
                        if higher == 0 { "; no value has more, so there is no single 'most common' here".to_string() } else { format!("; {higher} value(s) rank above the tie") }
                    ),
                }),
            );
        }
        if result.missing > 0 {
            o.insert("missing".into(), json!(result.missing));
        }
        if let Some(spans) = &result.spans {
            o.insert("spans".into(), json!(spans));
        }
        out.push(Value::Object(o));
    }
    Ok(Value::Array(out))
}

fn query(s: &Session, req: &QueryRequest) -> Result<Value, String> {
    let mut resolver = Resolver::new(s);
    let plan = resolver.request(req)?;
    let log = resolver.log;
    let Some(plan) = plan else {
        return Ok(choices(s, &log));
    };
    let m = plan.models[0];
    let (graph, linked) = s.graphs_around(m);
    let count = s
        .reader
        .count_records_linked_expanding(&plan.query, graph, &linked, &s.registry, &s.expansion)
        .map_err(|e| e.to_string())?;
    let limit = req.limit.unwrap_or(DEFAULT_LIMIT).min(MAX_LIMIT) as usize;
    let offset = req.offset.unwrap_or(0) as usize;
    let mut out = Map::new();
    out.insert("count".into(), json!(count));
    if !req.count_only && limit > 0 && count > 0 {
        let ids = s
            .reader
            .resolve_page(
                &plan.query,
                graph,
                &linked,
                &s.registry,
                &s.expansion,
                limit,
                offset,
            )
            .map_err(|e| e.to_string())?;
        let entries = s.reader.resource_entries(&ids).map_err(|e| e.to_string())?;
        let several = plan.models.len() > 1;
        // Results whose value on a dated field the query touches is marked
        // approximate or uncertain. Only fields of the models being listed (a
        // condition inside a hop is about the linked record), and only where the
        // manifest says such values exist, so an unqualified head pays nothing.
        let mut qualified: HashMap<String, Map<String, Value>> = HashMap::new();
        for (m, f) in log.dated.iter().filter(|(m, _)| plan.models.contains(m)) {
            let field = &s.models[*m].fields[*f];
            let marked = s
                .reader
                .date_coverage_of(&field.node_id)
                .is_some_and(|c| c.approximate > 0 || c.uncertain > 0);
            if !marked {
                continue;
            }
            for (id, (approximate, uncertain)) in s
                .reader
                .date_qualifiers(&field.node_id, &ids)
                .map_err(|e| e.to_string())?
            {
                let marks: Vec<&str> = [(approximate, "approximate"), (uncertain, "uncertain")]
                    .into_iter()
                    .filter_map(|(on, name)| on.then_some(name))
                    .collect();
                qualified
                    .entry(id)
                    .or_default()
                    .insert(field.reference.clone(), json!(marks));
            }
        }
        let results: Vec<Value> = ids
            .iter()
            .map(|id| {
                let mut o = Map::new();
                o.insert("id".into(), json!(id));
                if let Some((graph_id, _, name, _)) = entries.get(id) {
                    if let Some(n) = name.as_deref().filter(|n| !n.is_empty() && *n != id) {
                        o.insert("name".into(), json!(n));
                    }
                    if several {
                        let model = s.model_index(graph_id).map(|m| s.models[m].name.clone());
                        o.insert(
                            "model".into(),
                            json!(model.unwrap_or_else(|| graph_id.clone())),
                        );
                    }
                }
                if let Some(q) = qualified.remove(id) {
                    o.insert("qualified".into(), Value::Object(q));
                }
                s.mark_into(&mut o, id);
                Value::Object(o)
            })
            .collect();
        let shown = offset + results.len();
        out.insert("results".into(), Value::Array(results));
        if count > shown {
            out.insert("more".into(), json!(count - shown));
        }
    }
    out.insert("resolved_as".into(), resolved_as(&plan, &log));
    if !plan.facets.is_empty() {
        out.insert("facets".into(), facets_json(s, &plan, req)?);
    }
    if count == 0 {
        out.insert("empty".into(), explain_empty(s, &plan)?);
        if log.text_used && s.base_form_hint().is_some() {
            out.insert("base_form".into(), json!(crate::lang::UNMATCHED_NOTE));
        }
    }
    if let ModelRef::Class(_) = &plan.query.model {
        out.insert(
            "models".into(),
            json!(plan
                .models
                .iter()
                .map(|m| s.models[*m].name.clone())
                .collect::<Vec<_>>()),
        );
    }
    log_json(&log, &mut out);
    let mut source = s.source(log.text_used);
    if log.text_used {
        // A text condition restricted to fields: where a layer's text index
        // does not cover one, the matches are not exhaustive for that layer.
        let gaps = s
            .reader
            .text_field_gaps(&plan.query, graph, &linked, &s.expansion)
            .map_err(|e| e.to_string())?;
        if !gaps.is_empty() {
            source["text_unindexed_fields"] = Value::Array(
                gaps.iter()
                    .map(|g| {
                        let model = s
                            .model_index(&g.store)
                            .map(|m| s.models[m].name.clone())
                            .unwrap_or_else(|| g.store.clone());
                        json!({"layer": g.layer, "model": model, "field": g.field})
                    })
                    .collect(),
            );
            source["text_fields_note"] = json!("text matches are not exhaustive: in the layers listed the text index does not cover the field named, so what those layers hold for it was not searched. `browse` a model to see which fields take a text filter.");
        }
    }
    out.insert("source".into(), source);
    Ok(Value::Object(out))
}

// ---------------------------------------------------------------- browse

fn page<T>(all: Vec<T>, req: &BrowseRequest) -> (Vec<T>, usize) {
    let limit = req.limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE) as usize;
    let offset = req.offset.unwrap_or(0) as usize;
    let total = all.len();
    let kept: Vec<T> = all.into_iter().skip(offset).take(limit).collect();
    let more = total.saturating_sub(offset + kept.len());
    (kept, more)
}

fn child_json(scope: &Scope, i: usize) -> Value {
    let narrower = scope
        .index
        .children(i)
        .iter()
        .filter(|c| scope.in_scope(**c as usize))
        .count();
    let mut o = Map::new();
    o.insert("id".into(), json!(scope.index.item(i).id));
    let label = scope.index.label(i);
    if label != scope.index.item(i).id {
        o.insert("label".into(), json!(label));
    }
    o.insert("records".into(), json!(scope.records[i]));
    if narrower > 0 {
        o.insert("narrower".into(), json!(narrower));
    }
    o.insert("in_scope".into(), json!(scope.origin(i)));
    Value::Object(o)
}

fn browse(s: &Session, req: &BrowseRequest) -> Result<Value, String> {
    // By description: the nearest terms or fields, not one level of a walk.
    if let Some(text) = &req.describe {
        return crate::describe::browse_describe(s, req, text);
    }
    let mut resolver = Resolver::new(s);
    let Some(model_slot) = &req.model else {
        // The whole vocabulary beneath one concept: no field, so no counts.
        let Some(slot) = &req.concept else {
            return Err("browse: give \"model\" (its fields), \"model\" and \"field\" (that field's vocabulary), or \"concept\" (what is beneath it)".into());
        };
        if req.field.is_some() {
            return Err("browse: \"field\" needs \"model\"".into());
        }
        let vocab = s.vocab()?;
        let at = match slot {
            Slot::Exact(id) if vocab.index.position(id).is_some() => {
                vocab.index.position(id).unwrap()
            }
            other => {
                let names = match other {
                    Slot::Exact(id) => vec![id.clone()],
                    Slot::Guess(g) => g.names(),
                };
                let mut guess = Guess::any(names.clone());
                if let Slot::Guess(g) = other {
                    for h in g.hints() {
                        guess = guess.under(h);
                    }
                }
                let scores = score(&vocab.index, &guess, &s.params);
                let all = ranked(&vocab.index, &scores, &|_| true);
                let outcome = decide_ranked(&all, &s.params, CANDIDATE_CAP);
                if outcome.status != Status::Resolved {
                    let list: Vec<Value> = outcome
                        .candidates
                        .iter()
                        .take(CANDIDATE_CAP)
                        .map(|c| {
                            CandidateOut {
                                id: vocab.index.item(c.item).id.clone(),
                                label: vocab.index.label(c.item).to_string(),
                                path: vocab.index.path_string(c.item),
                                ..Default::default()
                            }
                            .to_json()
                        })
                        .collect();
                    return Ok(json!({
                        "status": "needs_choice",
                        "needs_choice": [{"slot": "concept", "guess": names,
                            "status": if outcome.status == Status::Ambiguous { "ambiguous" } else { "unmatched" },
                            "candidates": list}],
                        "source": s.source(false)
                    }));
                }
                outcome.candidates[0].item
            }
        };
        let mut kids: Vec<usize> = vocab
            .index
            .children(at)
            .iter()
            .map(|c| *c as usize)
            .collect();
        kids.sort_by(|a, b| vocab.index.label(*a).cmp(vocab.index.label(*b)));
        let (kept, more) = page(kids, req);
        let mut out = json!({
            "concept": {"id": vocab.index.item(at).id, "label": vocab.index.label(at), "path": vocab.index.path_string(at)},
            "narrower": kept.iter().map(|&i| {
                let n = vocab.index.children(i).len();
                let mut o = json!({"id": vocab.index.item(i).id, "label": vocab.index.label(i)});
                if n > 0 { o["narrower"] = json!(n); }
                o
            }).collect::<Vec<_>>(),
            "note": "no record counts without a field: give \"model\" and \"field\" to see how many records use each term",
        });
        if more > 0 {
            out["more"] = json!(more);
        }
        out["source"] = s.source(false);
        return Ok(out);
    };

    let picked = crate::fields::resolve_model(
        &s.models,
        model_slot,
        "model",
        &s.params,
        &s.expansion,
        &mut resolver.log,
    )
    .and_then(|p| s.refuse_excluded(p))?;
    let Pick::Done(model) = picked else {
        return Ok(choices(s, &resolver.log));
    };
    let Some(field_slot) = &req.field else {
        if req.concept.is_some() {
            return Err(
                "browse: \"concept\" with \"model\" needs \"field\" (whose vocabulary is meant)"
                    .into(),
            );
        }
        // The fields of the model(s).
        let mut rows: Vec<(usize, usize)> = Vec::new();
        let mut cut = 0;
        for &m in &model.models {
            for f in 0..s.models[m].fields.len() {
                // Grouping nodes hold no value; they show up as the path of
                // the fields beneath them.
                if s.models[m].fields[f].datatype == "semantic" {
                    continue;
                }
                if s.denied(&s.models[m].fields[f]).is_some() {
                    cut += 1;
                } else {
                    rows.push((m, f));
                }
            }
        }
        let (rel_known, rel) = match s.reader.relationships(None, None, None) {
            SummaryAnswer::Known(r) => (true, r),
            SummaryAnswer::Unknown { partial } => (false, partial),
        };
        let _ = rel_known;
        let (kept, more) = page(rows, req);
        let mut list = Vec::new();
        for (m, f) in kept {
            let field = &s.models[m].fields[f];
            let mut o = Map::new();
            o.insert("id".into(), json!(field.reference));
            if field.name != field.reference {
                o.insert("name".into(), json!(field.name));
            }
            if field.path != field.reference {
                o.insert("path".into(), json!(field.path));
            }
            o.insert("datatype".into(), json!(field.datatype));
            o.insert("filter".into(), json!(filter_of(field)));
            if !field.classes.is_empty() {
                o.insert("class".into(), json!(field.classes.join(", ")));
            }
            if !field.properties.is_empty() {
                o.insert("property".into(), json!(field.properties.join(", ")));
            }
            if model.models.len() > 1 {
                o.insert("model".into(), json!(s.models[m].name));
            }
            match filter_of(field) {
                "link" => {
                    let mut to: Vec<Value> = Vec::new();
                    let mut seen: Vec<Option<String>> = Vec::new();
                    for r in rel.iter().filter(|r| r.src_node == field.node_id) {
                        if seen.contains(&r.tgt_graph) {
                            continue;
                        }
                        seen.push(r.tgt_graph.clone());
                        let n: u64 = rel
                            .iter()
                            .filter(|x| x.src_node == field.node_id && x.tgt_graph == r.tgt_graph)
                            .map(|x| x.edge_count)
                            .sum();
                        let name = r
                            .tgt_graph
                            .as_deref()
                            .map(|g| {
                                s.model_index(g)
                                    .map(|i| s.models[i].name.clone())
                                    .unwrap_or_else(|| g.to_string())
                            })
                            .unwrap_or_else(|| "(records not in this layer)".into());
                        to.push(json!({"model": name, "links": n}));
                    }
                    for d in &field.target_models {
                        if !seen.contains(&Some(d.clone())) {
                            let name = s
                                .model_index(d)
                                .map(|i| s.models[i].name.clone())
                                .unwrap_or_else(|| d.clone());
                            to.push(json!({"model": name, "links": 0}));
                        }
                    }
                    if !to.is_empty() {
                        o.insert("links_to".into(), Value::Array(to));
                    }
                }
                "concept" => {
                    let scope = s.scope(&[(m, f)])?;
                    let mut v = Map::new();
                    v.insert("observed".into(), json!(scope.observed_count));
                    match (&scope.declared_collection, scope.declared_usable) {
                        (Some(c), true) => {
                            v.insert("declared".into(), json!(scope.declared_count));
                            v.insert("collection".into(), json!(c));
                        }
                        (Some(c), false) => {
                            v.insert(
                                "declared".into(),
                                json!(format!("the model names collection {c}, but these layers do not list its members")),
                            );
                        }
                        (None, _) => {}
                    }
                    o.insert("vocabulary".into(), Value::Object(v));
                }
                _ => {}
            }
            // Only what `remember` would refuse is marked: the rest is writable.
            if let (true, Some(why)) = (
                s.memory.is_some(),
                crate::memory::unwritable(&field.datatype),
            ) {
                o.insert("writable".into(), json!(false));
                o.insert("not_writable_because".into(), json!(why));
            }
            list.push(Value::Object(o));
        }
        let mut out = json!({
            "model": model.models.iter().map(|m| json!({"id": s.models[*m].graph_id, "name": s.models[*m].name})).collect::<Vec<_>>(),
            "fields": list,
        });
        if s.memory.is_some() {
            out["remember"] = json!("`remember` can set every field listed here, except one marked \"writable\": false. A field whose \"path\" has a group before it (GROUP.FIELD) belongs to an entry of that group: fields of one group set together make one entry.");
        }
        if more > 0 {
            out["more"] = json!(more);
        }
        if cut > 0 {
            out["out_of_scope"] = json!(format!("{cut} field(s) of this model are out of scope for this tier (excluded at emit) and are not in these layers"));
        }
        log_json(&resolver.log, out.as_object_mut().unwrap());
        out["source"] = s.source(false);
        return Ok(out);
    };

    // A field's vocabulary: its top terms, or the terms beneath one.
    let Pick::Done(field) = resolver.field(&model.models, field_slot, Want::Concept, "field")?
    else {
        return Ok(choices(s, &resolver.log));
    };
    let scope = s.scope(&field.fields)?;
    let (at, mut kids): (Option<usize>, Vec<usize>) = match &req.concept {
        Some(slot) => {
            let Pick::Done(id) = resolver.concept(&field.fields, slot, "concept")? else {
                return Ok(choices(s, &resolver.log));
            };
            let Some(i) = scope.index.position(&id) else {
                return Err(format!(
                    "browse: concept '{id}' is not in this field's vocabulary"
                ));
            };
            (
                Some(i),
                scope
                    .index
                    .children(i)
                    .iter()
                    .map(|c| *c as usize)
                    .filter(|c| scope.in_scope(*c))
                    .collect(),
            )
        }
        None => (
            None,
            (0..scope.index.len())
                .filter(|&i| {
                    scope.in_scope(i)
                        && !scope
                            .index
                            .parents(i)
                            .iter()
                            .any(|p| scope.in_scope(*p as usize))
                })
                .collect(),
        ),
    };
    kids.sort_by(|a, b| {
        scope.records[*b]
            .cmp(&scope.records[*a])
            .then_with(|| scope.index.label(*a).cmp(scope.index.label(*b)))
    });
    let (kept, more) = page(kids, req);
    let mut out = Map::new();
    out.insert(
        "field".into(),
        json!(field
            .fields
            .iter()
            .map(|(m, f)| format!(
                "{}.{}",
                s.models[*m].name, s.models[*m].fields[*f].reference
            ))
            .collect::<Vec<_>>()
            .join(", ")),
    );
    if let Some(i) = at {
        out.insert(
            "concept".into(),
            json!({"id": scope.index.item(i).id, "label": scope.index.label(i), "path": scope.index.path_string(i), "records": scope.records[i]}),
        );
    }
    out.insert(
        if at.is_some() { "narrower" } else { "top" }.into(),
        Value::Array(kept.iter().map(|&i| child_json(&scope, i)).collect()),
    );
    if more > 0 {
        out.insert("more".into(), json!(more));
    }
    let mut v = Map::new();
    v.insert("observed".into(), json!(scope.observed_count));
    if let Some(c) = &scope.declared_collection {
        if scope.declared_usable {
            v.insert("declared".into(), json!(scope.declared_count));
        } else {
            v.insert("declared".into(), json!(format!("collection {c} is named by the model, but these layers do not list its members")));
        }
    }
    v.insert(
        "counts".into(),
        json!(if scope.rollup {
            "records carrying the term or a narrower one"
        } else {
            "records carrying exactly this term (no hierarchy in these layers)"
        }),
    );
    out.insert("vocabulary".into(), Value::Object(v));
    log_json(&resolver.log, &mut out);
    out.insert("source".into(), s.source(false));
    Ok(Value::Object(out))
}

// ---------------------------------------------------------------- get

pub(crate) fn drop_nulls(v: &mut Value) {
    match v {
        Value::Object(o) => {
            o.retain(|_, x| !x.is_null());
            o.values_mut().for_each(drop_nulls);
        }
        Value::Array(a) => a.iter_mut().for_each(drop_nulls),
        _ => {}
    }
}

/// Keep, of a hydrated record, only the values at the `wanted` aliases and the
/// nodes on the way down to them. `false` = nothing wanted beneath `v`.
fn keep_fields(v: &mut Value, wanted: &HashSet<&str>) -> bool {
    match v {
        Value::Object(o) => {
            o.retain(|k, x| wanted.contains(k.as_str()) || keep_fields(x, wanted));
            !o.is_empty()
        }
        Value::Array(a) => {
            a.retain_mut(|x| keep_fields(x, wanted));
            !a.is_empty()
        }
        _ => false,
    }
}

/// What a record's link fields point at: alias → the linked ids, and id → name
/// for every one the tiles' title cache names.
pub(crate) fn links_of(
    model: &crate::session::Model,
    tiles: &[alizarin_core::StaticTile],
) -> (HashMap<String, Vec<String>>, HashMap<String, String>) {
    fn ids_in(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(o) => {
                if let Some(id) = o.get("resourceId").and_then(Value::as_str) {
                    if !out.iter().any(|x| x == id) {
                        out.push(id.to_string());
                    }
                }
                o.values().for_each(|x| ids_in(x, out));
            }
            Value::Array(a) => a.iter().for_each(|x| ids_in(x, out)),
            _ => {}
        }
    }
    let mut by_alias: HashMap<String, Vec<String>> = HashMap::new();
    let mut names: HashMap<String, String> = HashMap::new();
    for field in model.fields.iter().filter(|f| filter_of(f) == "link") {
        let ids = by_alias.entry(field.alias.clone()).or_default();
        for t in tiles {
            if let Some(v) = t.data.get(&field.node_id) {
                ids_in(v, ids);
            }
        }
    }
    // The emitter's title cache, in either form a head carries it.
    for t in tiles {
        let Some(cache) = t.data.get(ros_madair_handlers::linkcut::CACHE_KEY) else {
            continue;
        };
        for e in ros_madair_handlers::linkcut::cache_entries(cache) {
            if let Some((id, title)) = ros_madair_handlers::linkcut::entry_title(e, None) {
                names.insert(id.to_string(), title);
            }
        }
    }
    (by_alias, names)
}

/// Show each linked record of a hydrated tree as `{"id", "name"}`. Hydration
/// leaves either the bare id (no title cache) or the title alone (the id
/// lost); `ids` are what the field links to in this record and `names` what
/// they are called. A value that cannot be tied to one id is left as it is.
fn name_links(
    v: &mut Value,
    links: &HashMap<String, Vec<String>>,
    names: &HashMap<String, String>,
) {
    fn leaf(v: &mut Value, ids: &[String], names: &HashMap<String, String>) {
        match v {
            Value::Array(a) => a.iter_mut().for_each(|x| leaf(x, ids, names)),
            Value::String(text) => {
                let id = if ids.iter().any(|i| i == text) {
                    Some(text.clone())
                } else {
                    let mut same = ids
                        .iter()
                        .filter(|i| names.get(*i).is_some_and(|n| n == text));
                    match (same.next(), same.next()) {
                        (Some(one), None) => Some(one.clone()),
                        _ => None,
                    }
                };
                if let Some(id) = id {
                    *v = match names.get(&id) {
                        Some(name) => json!({"id": id, "name": name}),
                        None => json!({"id": id}),
                    };
                }
            }
            _ => {}
        }
    }
    match v {
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                match links.get(k) {
                    Some(ids) => leaf(x, ids, names),
                    None => name_links(x, links, names),
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| name_links(x, links, names)),
        _ => {}
    }
}

fn get(s: &Session, req: &GetRequest) -> Result<Value, String> {
    let given = req.id.trim();
    let mut entries = s
        .reader
        .resource_entries(&[given.to_string()])
        .map_err(|e| e.to_string())?;
    let mut id = given.to_string();
    if entries.is_empty() {
        // A URL (or path) ending in the id.
        if let Some(tail) = given
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .filter(|t| !t.is_empty() && *t != given)
        {
            entries = s
                .reader
                .resource_entries(&[tail.to_string()])
                .map_err(|e| e.to_string())?;
            id = tail.to_string();
        }
    }
    let Some((graph_id, _, name, description)) = entries.get(&id) else {
        return Err(format!("no record with id '{given}' in these layers"));
    };
    let req = &GetRequest {
        id,
        fields: req.fields.clone(),
        history: req.history,
    };
    let Some(m) = s.model_index(graph_id) else {
        return Err(format!(
            "record '{}' belongs to model {graph_id}, whose graph the server was not given",
            req.id
        ));
    };
    let model = &s.models[m];
    let mut resolver = Resolver::new(s);
    let mut tiles = s
        .reader
        .resource_tiles(&req.id)
        .map_err(|e| e.to_string())?;
    // The record's tiles as the stack composes them: what a remembered fact
    // must be among to be one the answer shows.
    let visible: HashSet<String> = tiles.iter().filter_map(|t| t.tileid.clone()).collect();
    let mut wanted: Vec<String> = Vec::new();
    let mut wanted_aliases: HashSet<&str> = HashSet::new();
    if !req.fields.is_empty() {
        // Only the named fields' nodegroups are hydrated.
        let mut groups: Vec<String> = Vec::new();
        for (i, slot) in req.fields.iter().enumerate() {
            let Pick::Done(pick) =
                resolver.field(&[m], slot, Want::Any, &format!("fields[{i}]"))?
            else {
                continue;
            };
            for (fm, f) in &pick.fields {
                let field = &s.models[*fm].fields[*f];
                wanted.push(field.reference.clone());
                wanted_aliases.insert(field.alias.as_str());
                // The field's nodegroup and those of the nodes above it.
                let parts: Vec<&str> = field.path.split('.').collect();
                for k in 1..=parts.len() {
                    let prefix = parts[..k].join(".");
                    if let Some(ng) = model
                        .fields
                        .iter()
                        .find(|x| x.path == prefix)
                        .and_then(|x| x.nodegroup.clone())
                    {
                        if !groups.contains(&ng) {
                            groups.push(ng);
                        }
                    }
                }
            }
        }
        if !resolver.log.pending.is_empty() {
            return Ok(choices(s, &resolver.log));
        }
        tiles.retain(|t| groups.contains(&t.nodegroup_id));
    }
    let langs: Vec<&str> = s.languages.iter().map(String::as_str).collect();
    // Read from the tiles before the tree builder takes them.
    let (links, mut link_names) = links_of(model, &tiles);
    let mut tree = ros_madair_duck::hydrate_tiles_with_labels(
        tiles,
        &req.id,
        &model.graph,
        s.labels()?,
        &langs,
    )
    .map_err(|e| format!("hydrate: {e}"))?;
    // Already said above as `id` and `model`; and no nulls in an answer.
    if let Some(o) = tree.as_object_mut() {
        o.remove("graph_id");
        o.remove("resourceinstanceid");
    }
    drop_nulls(&mut tree);
    if !req.fields.is_empty() {
        // A nodegroup holds other fields too: only those asked for are returned.
        if !keep_fields(&mut tree, &wanted_aliases) {
            tree = json!({});
        }
    }
    let unnamed: Vec<String> = links
        .iter()
        .filter(|(alias, _)| wanted_aliases.is_empty() || wanted_aliases.contains(alias.as_str()))
        .flat_map(|(_, ids)| ids.iter())
        .filter(|id| !link_names.contains_key(*id))
        .cloned()
        .collect();
    if !unnamed.is_empty() {
        link_names.extend(s.reader.descriptors(&unnamed).map_err(|e| e.to_string())?);
    }
    s.withhold_excluded_names(&mut link_names)?;
    name_links(&mut tree, &links, &link_names);
    let mut out = Map::new();
    out.insert("id".into(), json!(req.id));
    out.insert("model".into(), json!(model.name));
    if let Some(n) = name.as_deref().filter(|n| !n.is_empty()) {
        out.insert("name".into(), json!(n));
    }
    if let Some(d) = description.as_deref().filter(|d| !d.is_empty()) {
        out.insert("description".into(), json!(d));
    }
    let size = tree.to_string().chars().count();
    if size > MAX_RECORD_CHARS {
        let keys: Vec<String> = tree
            .as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default();
        out.insert(
            "too_large".into(),
            json!(format!(
                "the record is {size} characters; name the fields you need in \"fields\""
            )),
        );
        out.insert("fields_present".into(), json!(keys));
    } else {
        out.insert("record".into(), tree);
    }
    if !wanted.is_empty() {
        out.insert("fields".into(), json!(wanted));
    }
    if let Some(r) = s.remembered_json(&req.id, model, &visible, req.history) {
        out.insert("remembered".into(), r);
    }
    log_json(&resolver.log, &mut out);
    out.insert("source".into(), s.source(false));
    Ok(Value::Object(out))
}
