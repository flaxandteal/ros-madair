// SPDX-License-Identifier: AGPL-3.0-or-later
//! A small game world with a CIDOC-like shape, for the scripted scene test:
//! people, places, events, a group, a rules model, and an `Informant` model
//! that the tiered head excludes.
//!
//! ```text
//! Person    (E21)  epithet "Also Known As" (string), role (Roles), born (edtf),
//!                  lives_in -> Place (P74), member_of -> Group (P107i),
//!                  handler -> Informant, secret_notes (string; cut by the tier)
//! Place     (E53)  kind (Place Types), within -> Place (P89)
//! Event     (E5)   when (edtf), took_place_at -> Place (P7),
//!                  participants -> Person (P11), kind (Event Types), account (string)
//! Group     (E74)  seat -> Place, founded (edtf)
//! Rule      (E29)  category (Rule Categories), text (string)
//! Informant (E21)  watches -> Person, cover (string)        (excluded model)
//! ```
//!
//! | person | name          | epithet  | role      | born  | lives in        | group    |
//! |--------|---------------|----------|-----------|-------|-----------------|----------|
//! | 1      | Brannoc Reed  | Old Bran | Innkeeper | 0771  | The Gilded Eel  | Ferrymen |
//! | 2      | Brannoc Vale  |          | Warden    | 0790~ | Cael Tower      |          |
//! | 3      | Maera Tolland |          | Smith     |       | Hollowmere      |          |
//! | 4      | Ysolde Marr   | the Eel  | Ferryman  | 0785? | Marrow Ford     | Ferrymen |
//! | 5      | Dunmor Hale   |          | Innkeeper |       | Marrow Ford     |          |
//!
//! | place | name           | kind    | within      | description                                      |
//! |-------|----------------|---------|-------------|--------------------------------------------------|
//! | 1     | Hollowmere     | Village |             | A fen village on the Mere road.                  |
//! | 2     | The Gilded Eel | Inn     | Hollowmere  | An inn by the water, known for its eel pie.      |
//! | 3     | Cael Tower     | Tower   | Marrow Ford | A ruined tower above the ford.                   |
//! | 4     | Marrow Ford    | Ford    |             | The only crossing of the Marrow for a day's walk.|
//! | 5     | Greywatch      | Tower   | Hollowmere  | A watch tower, still garrisoned.                 |
//!
//! | event | name                      | when                  | at             | participants      | kind    |
//! |-------|---------------------------|-----------------------|----------------|-------------------|---------|
//! | 1     | The Burning of Cael Tower | 0811-10               | Cael Tower     | person 2, 4       | Fire    |
//! | 2     | The Ferrymen's Moot       | 0812-03               | The Gilded Eel | person 1, 3, 4    | Meeting |
//! | 3     | Skirmish at Marrow Ford   | 0809                  | Marrow Ford    | person 2          | Battle  |
//! | 4     | The Founding Feast        | 0795/0796             | The Gilded Eel | person 1          | Meeting |
//! | 5     | A Quiet Bargain           | some night after rain | The Gilded Eel | person 1          | Meeting |
//! | 6     | The Long Watch            | 0810/..               | Cael Tower     | person 2          |         |
//!
//! Group 1 "The Ferrymen", seat Marrow Ford, founded 0760~.
//! Rules: 1 "Morale" (Morale), 2 "Dual Weapons" (Combat), 3 "Travel by Water" (Travel).
//! Informant 1 "Sable Wren" (cover: pedlar) watches person 1; person 1's handler is Sable Wren;
//! person 1's secret notes: "smuggles saltpetre".

#![allow(dead_code)]

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::OnceLock;

use serde_json::{json, Value};

use crate::fixture::{crm, emit_docs_text, link, model, ng, nid, F};

pub const G_PERSON: &str = "b1000000-0000-4000-8000-0000000000a0";
pub const G_PLACE: &str = "b2000000-0000-4000-8000-0000000000a0";
pub const G_EVENT: &str = "b3000000-0000-4000-8000-0000000000a0";
pub const G_GROUP: &str = "b4000000-0000-4000-8000-0000000000a0";
pub const G_RULE: &str = "b5000000-0000-4000-8000-0000000000a0";
pub const G_INFORMANT: &str = "b6000000-0000-4000-8000-0000000000a0";

pub const C_ROLES: &str = "d1000000-0000-4000-8000-000000000001";
pub const C_PLACE_TYPES: &str = "d1000000-0000-4000-8000-000000000002";
pub const C_EVENT_TYPES: &str = "d1000000-0000-4000-8000-000000000003";
pub const C_RULE_CATEGORIES: &str = "d1000000-0000-4000-8000-000000000004";

pub fn concept(n: u8) -> String {
    format!("d0000000-0000-4000-8000-0000000000{n:02}")
}
pub const INNKEEPER: u8 = 1;
pub const SMITH: u8 = 2;
pub const WARDEN: u8 = 3;
pub const FERRYMAN: u8 = 4;
pub const INN: u8 = 11;
pub const TOWER: u8 = 12;
pub const VILLAGE: u8 = 13;
pub const FORD: u8 = 14;
pub const BATTLE: u8 = 21;
pub const FIRE: u8 = 22;
pub const MEETING: u8 = 23;
pub const COMBAT: u8 = 31;
pub const MORALE: u8 = 32;
pub const TRAVEL: u8 = 33;

// Person field numbers (0 is the label).
pub const P_EPITHET: u8 = 1;
pub const P_ROLE: u8 = 2;
pub const P_BORN: u8 = 3;
pub const P_LIVES_IN: u8 = 4;
pub const P_MEMBER_OF: u8 = 5;
pub const P_HANDLER: u8 = 6;
pub const P_SECRET: u8 = 7;

pub fn person(n: u8) -> String {
    format!("61000000-0000-4000-8000-0000000000{n:02}")
}
pub fn place(n: u8) -> String {
    format!("62000000-0000-4000-8000-0000000000{n:02}")
}
pub fn event(n: u8) -> String {
    format!("63000000-0000-4000-8000-0000000000{n:02}")
}
pub fn group(n: u8) -> String {
    format!("64000000-0000-4000-8000-0000000000{n:02}")
}
pub fn rule(n: u8) -> String {
    format!("65000000-0000-4000-8000-0000000000{n:02}")
}
pub fn informant(n: u8) -> String {
    format!("66000000-0000-4000-8000-0000000000{n:02}")
}

/// What must never appear in an answer of the tiered stack: the excluded
/// model's record names and text, and the text of the excluded field.
pub const WITHHELD: [&str; 4] = ["sable", "wren", "pedlar", "saltpetre"];

fn list(c: &str) -> Value {
    json!({"controlledList": c})
}
fn to(graph: &str) -> Value {
    json!({"graphs": [{"graphid": graph}]})
}

pub fn graphs() -> Vec<(&'static str, Value)> {
    let l = "resource-instance-list";
    vec![
        (
            G_PERSON,
            model(
                G_PERSON,
                "Person",
                "E21_Person",
                &[
                    F("epithet", "Also Known As", "string", None, None, json!({})),
                    F(
                        "role",
                        "Role",
                        "reference",
                        crm("E55_Type"),
                        crm("P2_has_type"),
                        list(C_ROLES),
                    ),
                    F(
                        "born",
                        "Born",
                        "edtf",
                        crm("E52_Time-Span"),
                        None,
                        json!({}),
                    ),
                    F(
                        "lives_in",
                        "Lives In",
                        l,
                        crm("E53_Place"),
                        crm("P74_has_current_or_former_residence"),
                        to(G_PLACE),
                    ),
                    F(
                        "member_of",
                        "Member Of",
                        l,
                        crm("E74_Group"),
                        crm("P107i_is_current_or_former_member_of"),
                        to(G_GROUP),
                    ),
                    F(
                        "handler",
                        "Handler",
                        l,
                        crm("E21_Person"),
                        None,
                        to(G_INFORMANT),
                    ),
                    F(
                        "secret_notes",
                        "Secret Notes",
                        "string",
                        None,
                        None,
                        json!({}),
                    ),
                ],
            ),
        ),
        (
            G_PLACE,
            model(
                G_PLACE,
                "Place",
                "E53_Place",
                &[
                    F(
                        "kind",
                        "Kind",
                        "reference",
                        crm("E55_Type"),
                        crm("P2_has_type"),
                        list(C_PLACE_TYPES),
                    ),
                    F(
                        "within",
                        "Within",
                        l,
                        crm("E53_Place"),
                        crm("P89_falls_within"),
                        to(G_PLACE),
                    ),
                ],
            ),
        ),
        (
            G_EVENT,
            model(
                G_EVENT,
                "Event",
                "E5_Event",
                &[
                    F(
                        "when",
                        "When",
                        "edtf",
                        crm("E52_Time-Span"),
                        crm("P4_has_time-span"),
                        json!({}),
                    ),
                    F(
                        "took_place_at",
                        "Took Place At",
                        l,
                        crm("E53_Place"),
                        crm("P7_took_place_at"),
                        to(G_PLACE),
                    ),
                    F(
                        "participants",
                        "Participants",
                        l,
                        crm("E21_Person"),
                        crm("P11_had_participant"),
                        to(G_PERSON),
                    ),
                    F(
                        "kind",
                        "Kind",
                        "reference",
                        crm("E55_Type"),
                        crm("P2_has_type"),
                        list(C_EVENT_TYPES),
                    ),
                    F("account", "Account", "string", None, None, json!({})),
                ],
            ),
        ),
        (
            G_GROUP,
            model(
                G_GROUP,
                "Group",
                "E74_Group",
                &[
                    F(
                        "seat",
                        "Seat",
                        l,
                        crm("E53_Place"),
                        crm("P74_has_current_or_former_residence"),
                        to(G_PLACE),
                    ),
                    F(
                        "founded",
                        "Founded",
                        "edtf",
                        crm("E52_Time-Span"),
                        None,
                        json!({}),
                    ),
                ],
            ),
        ),
        (
            G_RULE,
            model(
                G_RULE,
                "Rule",
                "E29_Design_or_Procedure",
                &[
                    F(
                        "category",
                        "Category",
                        "reference",
                        crm("E55_Type"),
                        crm("P2_has_type"),
                        list(C_RULE_CATEGORIES),
                    ),
                    F("text", "Text", "string", None, None, json!({})),
                ],
            ),
        ),
        (
            G_INFORMANT,
            model(
                G_INFORMANT,
                "Informant",
                "E21_Person",
                &[
                    F(
                        "watches",
                        "Watches",
                        l,
                        crm("E21_Person"),
                        None,
                        to(G_PERSON),
                    ),
                    F("cover", "Cover", "string", None, None, json!({})),
                ],
            ),
        ),
    ]
}

pub fn vocabulary() -> Value {
    let c = |n: u8, label: &str| json!({"id": concept(n), "prefLabel": {"en": label}});
    json!([
        {"id": C_ROLES, "name": "Roles", "concepts": [
            {"id": concept(INNKEEPER), "prefLabel": {"en": "Innkeeper"}, "altLabels": {"en": ["taverner"]},
             "scopeNote": {"en": "Keeps an inn or tavern and its guests."}},
            {"id": concept(SMITH), "prefLabel": {"en": "Smith"}, "altLabels": {"en": ["blacksmith"]}},
            c(WARDEN, "Warden"), c(FERRYMAN, "Ferryman"),
        ]},
        {"id": C_PLACE_TYPES, "name": "Place Types", "concepts": [
            c(INN, "Inn"),
            {"id": concept(TOWER), "prefLabel": {"en": "Tower"}, "scopeNote": {"en": "A tall fortified structure."}},
            c(VILLAGE, "Village"), c(FORD, "Ford"),
        ]},
        {"id": C_EVENT_TYPES, "name": "Event Types", "concepts": [c(BATTLE, "Battle"), c(FIRE, "Fire"), c(MEETING, "Meeting")]},
        {"id": C_RULE_CATEGORIES, "name": "Rule Categories", "concepts": [c(COMBAT, "Combat"), c(MORALE, "Morale"), c(TRAVEL, "Travel")]},
    ])
}

fn text(t: &str) -> Value {
    json!({"en": {"value": t, "direction": "ltr"}})
}

fn resource(graph: &str, id: &str, name: &str, description: &str, fields: &[(u8, Value)]) -> Value {
    let tile = |field: u8, value: Value| {
        json!({"tileid": format!("{field}0{}", &id[2..]), "nodegroup_id": ng(graph, field), "parenttile_id": null,
               "resourceinstance_id": id, "sortorder": 0, "provisionaledits": null, "data": {nid(graph, field): value}})
    };
    let mut tiles = vec![tile(0, text(name))];
    for (field, v) in fields {
        tiles.push(tile(*field, v.clone()));
    }
    json!({"resourceinstance": {"resourceinstanceid": id, "graph_id": graph, "name": name, "legacyid": null,
            "descriptors": {"en": {"name": name, "description": description, "map_popup": ""}}},
           "tiles": tiles})
}

pub const MORALE_TEXT: &str = "Enemies must pass a WIL save to avoid fleeing when they take their first casualty, and again when they lose half their number.";

pub fn resources() -> Vec<(&'static str, Vec<Value>)> {
    let c = |n: u8| json!([concept(n)]);
    let (p, pl) = (G_PERSON, G_PLACE);
    vec![
        ("person", vec![
            resource(p, &person(1), "Brannoc Reed", "", &[
                (P_EPITHET, text("Old Bran")), (P_ROLE, c(INNKEEPER)), (P_BORN, json!("0771")),
                (P_LIVES_IN, link(&[place(2)])), (P_MEMBER_OF, link(&[group(1)])),
                (P_HANDLER, link(&[informant(1)])), (P_SECRET, text("smuggles saltpetre"))]),
            resource(p, &person(2), "Brannoc Vale", "", &[
                (P_ROLE, c(WARDEN)), (P_BORN, json!("0790~")), (P_LIVES_IN, link(&[place(3)]))]),
            resource(p, &person(3), "Maera Tolland", "", &[(P_ROLE, c(SMITH)), (P_LIVES_IN, link(&[place(1)]))]),
            resource(p, &person(4), "Ysolde Marr", "", &[
                (P_EPITHET, text("the Eel")), (P_ROLE, c(FERRYMAN)), (P_BORN, json!("0785?")),
                (P_LIVES_IN, link(&[place(4)])), (P_MEMBER_OF, link(&[group(1)]))]),
            resource(p, &person(5), "Dunmor Hale", "", &[(P_ROLE, c(INNKEEPER)), (P_LIVES_IN, link(&[place(4)]))]),
        ]),
        ("place", vec![
            resource(pl, &place(1), "Hollowmere", "A fen village on the Mere road.", &[(1, c(VILLAGE))]),
            resource(pl, &place(2), "The Gilded Eel", "An inn by the water, known for its eel pie.", &[(1, c(INN)), (2, link(&[place(1)]))]),
            resource(pl, &place(3), "Cael Tower", "A ruined tower above the ford.", &[(1, c(TOWER)), (2, link(&[place(4)]))]),
            resource(pl, &place(4), "Marrow Ford", "The only crossing of the Marrow for a day's walk.", &[(1, c(FORD))]),
            resource(pl, &place(5), "Greywatch", "A watch tower, still garrisoned.", &[(1, c(TOWER)), (2, link(&[place(1)]))]),
        ]),
        ("event", vec![
            resource(G_EVENT, &event(1), "The Burning of Cael Tower", "", &[
                (1, json!("0811-10")), (2, link(&[place(3)])), (3, link(&[person(2), person(4)])), (4, c(FIRE)),
                (5, text("The tower burned for two nights. Nobody saw who set it."))]),
            resource(G_EVENT, &event(2), "The Ferrymen's Moot", "", &[
                (1, json!("0812-03")), (2, link(&[place(2)])), (3, link(&[person(1), person(3), person(4)])), (4, c(MEETING))]),
            resource(G_EVENT, &event(3), "Skirmish at Marrow Ford", "", &[
                (1, json!("0809")), (2, link(&[place(4)])), (3, link(&[person(2)])), (4, c(BATTLE))]),
            resource(G_EVENT, &event(4), "The Founding Feast", "", &[
                (1, json!("0795/0796")), (2, link(&[place(2)])), (3, link(&[person(1)])), (4, c(MEETING))]),
            resource(G_EVENT, &event(5), "A Quiet Bargain", "", &[
                (1, json!("some night after rain")), (2, link(&[place(2)])), (3, link(&[person(1)])), (4, c(MEETING))]),
            resource(G_EVENT, &event(6), "The Long Watch", "", &[
                (1, json!("0810/..")), (2, link(&[place(3)])), (3, link(&[person(2)]))]),
        ]),
        ("group", vec![
            resource(G_GROUP, &group(1), "The Ferrymen", "Those who work the Marrow crossings.", &[
                (1, link(&[place(4)])), (2, json!("0760~"))]),
        ]),
        ("rule", vec![
            resource(G_RULE, &rule(1), "Morale", "", &[(1, c(MORALE)), (2, text(MORALE_TEXT))]),
            resource(G_RULE, &rule(2), "Dual Weapons", "", &[(1, c(COMBAT)),
                (2, text("An attacker with a weapon in each hand rolls both damage dice and keeps the higher."))]),
            resource(G_RULE, &rule(3), "Travel by Water", "", &[(1, c(TRAVEL)),
                (2, text("Crossing a ford in flood needs a STR save; on a failure the character is swept downstream."))]),
        ]),
        ("informant", vec![
            resource(G_INFORMANT, &informant(1), "Sable Wren", "A pedlar who is not one.", &[
                (1, link(&[person(1)])), (2, text("pedlar"))]),
        ]),
    ]
}

/// The whole world: vocabulary, text index over every string field, title cache.
pub fn full() -> &'static (PathBuf, PathBuf) {
    static HEAD: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    HEAD.get_or_init(|| {
        emit_docs_text(
            "world",
            graphs(),
            resources(),
            None,
            Some(vocabulary()),
            Some("*"),
            true,
        )
    })
}

/// The same world as a player's tier: no `Informant` model, no `secret_notes`.
pub fn player() -> &'static (PathBuf, PathBuf) {
    static HEAD: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    HEAD.get_or_init(|| {
        let tier = ros_madair_emit::TierFilter {
            name: "player".into(),
            exclude_models: HashSet::from([G_INFORMANT.to_string()]),
            exclude_nodegroups: HashSet::from([ng(G_PERSON, P_SECRET)]),
            ..Default::default()
        };
        emit_docs_text(
            "world-player",
            graphs(),
            resources(),
            Some(tier),
            Some(vocabulary()),
            Some("*"),
            true,
        )
    })
}
