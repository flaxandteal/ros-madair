#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Emit input for the browser harness's "mixed" head: one small corpus that has
every store a facet reads, so each facet kind can be checked on the same data.

    gen_mixed.py <out_dir> [--sites 20000]

Writes two emit inputs, both a function of this code (no RNG):

  <out_dir>/base/      Site (title, notes, period, built, parish, dated) and Parish (name),
                       with a `Periods` collection labelled in English and Irish:

                         medieval -> early medieval, late medieval
                         prehistoric -> bronze age, iron age
                         post-medieval
                         modern

  <out_dir>/overlay/   every 100th Site re-emitted whole (new title, period, date,
                       parish) plus 50 Sites the base does not have. Same graphs,
                       same collection.

Site i: no period when i % 11 == 0, no date when i % 7 == 0, no parish when
i % 5 == 0, two parishes when i % 13 == 0.

`built` is a `date` field holding full days. `dated` (format 8) is an `edtf`
field whose values are intervals of days: a year, a month, a day, an approximate
year, a 25-year interval, a season, and — rarely — an open start (`../YYYY`), an
open end (`YYYY/..`) and a set, which is not readable and so not indexed. No
`dated` when i % 9 == 0. Years run 600 to 1999, as `built`'s do.
"""
import argparse
import json
import os
import uuid

NS = uuid.UUID("3d6a2b1c-52c1-4c0e-9b0f-7a1e5d2c9f10")
G_SITE = "b1000000-0000-4000-8000-0000000000a0"
G_PARISH = "b2000000-0000-4000-8000-0000000000a0"
COLLECTION = str(uuid.uuid5(NS, "collection/periods"))

# (key, parent, en, ga, en alternatives)
PERIODS = [
    ("medieval", None, "Medieval", "Meánaoiseach", ["Middle Ages"]),
    ("early-medieval", "medieval", "Early medieval", "Luath-mheánaoiseach", ["Early Christian"]),
    ("late-medieval", "medieval", "Late medieval", "Meánaoiseach déanach", []),
    ("prehistoric", None, "Prehistoric", "Réamhstairiúil", []),
    ("bronze-age", "prehistoric", "Bronze Age", "An Chré-umhaois", []),
    ("iron-age", "prehistoric", "Iron Age", "An Iarannaois", []),
    ("post-medieval", None, "Post-medieval", "Iar-mheánaoiseach", []),
    ("modern", None, "Modern", "Nua-aimseartha", ["Contemporary"]),
]
# Values a Site carries: leaves and parents both, so a roll-up differs from own-values.
USED = ["early-medieval", "late-medieval", "medieval", "bronze-age", "iron-age",
        "prehistoric", "post-medieval", "modern"]
WORDS = ["cairn", "ráth", "tower", "mill", "bridge", "well", "cross", "church", "fort",
         "quay", "kiln", "barrow", "souterrain", "abbey", "ford", "dolmen", "crannóg",
         "holy", "ruined", "stone", "earthen", "ringed", "upper", "lower", "old", "great"]
N_PARISHES = 40


def concept_id(key):
    return str(uuid.uuid5(NS, "concept/" + key))


def value_id(key, lang="en"):
    return str(uuid.uuid5(NS, "value/%s/%s" % (key, lang)))


def nid(graph, n):
    return "%s%x00000-0000-4000-8000-00000000000b" % (graph[:2], n)


def ngid(graph, n):
    return "%s%x00000-0000-4000-8000-00000000000a" % (graph[:2], n)


def model(graph, name, fields):
    """`fields`: (alias, datatype, config) — each its own cardinality-1 nodegroup."""
    root_id = "%sf00000-0000-4000-8000-0000000000a1" % graph[:2]
    root = {"nodeid": root_id, "name": name, "alias": name.lower(), "datatype": "semantic",
            "graph_id": graph, "istopnode": True}
    nodes, groups, edges = [root], [], []
    for i, (alias, datatype, config) in enumerate(fields):
        node = {"nodeid": nid(graph, i), "nodegroup_id": ngid(graph, i), "name": alias,
                "alias": alias, "datatype": datatype, "graph_id": graph, "istopnode": False,
                "is_collector": True, "isrequired": False, "issearchable": True,
                "exportable": False, "sortorder": 0}
        if config:
            node["config"] = config
        nodes.append(node)
        groups.append({"nodegroupid": ngid(graph, i), "cardinality": "1",
                       "parentnodegroup_id": None})
        edges.append({"edgeid": "%s-e%d" % (graph[:2], i), "domainnode_id": root_id,
                      "rangenode_id": nid(graph, i), "graph_id": graph})
    return {"graph": [{"graphid": graph, "name": name, "root": root, "nodes": nodes,
                       "nodegroups": groups, "edges": edges}]}


SITE_FIELDS = [("title", "string", None), ("notes", "string", None),
               ("period", "concept", {"rdmCollection": COLLECTION}),
               ("built", "date", None), ("parish", "resource-instance-list", None),
               ("dated", "edtf", None)]
TITLE, NOTES, PERIOD, BUILT, PARISH, DATED = range(6)


def dated(i, k):
    """Site i's `dated` value (None = no value)."""
    if i % 9 == 0:
        return None
    y = 600 + (k * 53) % 1400
    form = i % 8
    if form == 1:
        return "%04d-%02d" % (y, 1 + k % 12)
    if form == 2:
        return "%04d-%02d-%02d" % (y, 1 + k % 12, 1 + k % 28)
    if form == 3:
        return "%04d~" % y
    if form == 4:
        return "%04d/%04d" % (y, y + 25)
    if form == 5 and i % 40 == 5:
        return "../%04d" % y
    if form == 6:
        return "%04d-21" % y
    if form == 7 and i % 80 == 7:
        return "%04d/.." % y
    if form == 7 and i % 200 == 15:
        return "[%04d,%04d]" % (y, y + 1)
    return "%04d" % y


def site_id(i):
    return "b1100000-0000-4000-8000-%012x" % i


def parish_id(i):
    return "b2100000-0000-4000-8000-%012x" % i


def text(value):
    return {"en": {"value": value, "direction": "ltr"}}


def resource(graph, rid, name, fields):
    """`fields`: {field number: tile value}; one tile per field."""
    tiles = [{"tileid": str(uuid.uuid5(NS, "tile/%s/%d" % (rid, n))),
              "nodegroup_id": ngid(graph, n), "parenttile_id": None,
              "resourceinstance_id": rid, "sortorder": 0, "provisionaledits": None,
              "data": {nid(graph, n): value}} for n, value in sorted(fields.items())]
    return {"resourceinstance": {"resourceinstanceid": rid, "graph_id": graph, "name": name,
                                 "legacyid": None,
                                 "descriptors": {"en": {"name": name, "description": "",
                                                        "map_popup": ""}}},
            "tiles": tiles}


def site(i, overlay=False):
    k = i * 7 + (3 if overlay else 0)
    words = [WORDS[(k + j * (5 + i % 3)) % len(WORDS)] for j in range(2 + i % 3)]
    if overlay:
        words.append("resurveyed")
    title = " ".join(words).capitalize()
    notes = " ".join(WORDS[(k * 3 + j * 11) % len(WORDS)] for j in range(6 + i % 9))
    fields = {TITLE: text(title), NOTES: text(notes)}
    if i % 11 != 0:
        fields[PERIOD] = value_id(USED[(k // 2) % len(USED)])
    if i % 7 != 0:
        year = 600 + (k * 37) % 1400
        fields[BUILT] = "%04d-%02d-%02d" % (year, 1 + k % 12, 1 + k % 28)
    if i % 5 != 0:
        targets = [parish_id((k * k) % N_PARISHES)]
        if i % 13 == 0:
            targets.append(parish_id((k + 17) % N_PARISHES))
        fields[PARISH] = [{"resourceId": t} for t in targets]
    when = dated(i, k)
    if when is not None:
        fields[DATED] = when
    return resource(G_SITE, site_id(i), title, fields)


def write(path, value):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        json.dump(value, f, ensure_ascii=False)


def write_input(out, sites, parishes):
    write(os.path.join(out, "graphs", "site.json"), model(G_SITE, "Site", SITE_FIELDS))
    write(os.path.join(out, "graphs", "parish.json"),
          model(G_PARISH, "Parish", [("name", "string", None)]))
    # The vocabulary as alizarin's SkosCollection JSON: concepts nested under
    # their parent, alternative labels as {lang: [{id, value}]}. (It was written
    # in the RdmCollection form, a flat list with `broader`, until the emitter's
    # own loader for that was retired.)
    concepts, tops = {}, {}
    for key, parent, en, ga, alts in PERIODS:
        c = {"id": concept_id(key), "uri": "https://example.org/period/" + key,
             "prefLabels": {"en": {"id": value_id(key), "value": en},
                            "ga": {"id": value_id(key, "ga"), "value": ga}},
             "source": None, "sortOrder": None, "children": None}
        if alts:
            c["altLabels"] = {"en": [{"id": "", "value": a} for a in alts]}
        concepts[key] = c
    for key, parent, _en, _ga, _alts in PERIODS:
        if parent:
            concepts[parent]["children"] = (concepts[parent]["children"] or []) + [concepts[key]]
        else:
            tops[concept_id(key)] = concepts[key]
    write(os.path.join(out, "reference_data", "collections", "periods.json"),
          {"id": COLLECTION, "prefLabels": {"en": {"id": "", "value": "Periods"}},
           "concepts": tops})
    for start in range(0, len(sites), 5000):
        write(os.path.join(out, "resources", "site", "site_%05d.json" % (start // 5000)),
              {"business_data": {"resources": sites[start:start + 5000]}})
    if parishes:
        write(os.path.join(out, "resources", "parish", "parishes.json"),
              {"business_data": {"resources": parishes}})


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--sites", type=int, default=20000)
    a = ap.parse_args()
    parishes = [resource(G_PARISH, parish_id(i), "Parish %d" % i, {0: text("Parish %d" % i)})
                for i in range(N_PARISHES)]
    write_input(os.path.join(a.out, "base"), [site(i) for i in range(a.sites)], parishes)
    changed = [site(i, overlay=True) for i in range(0, a.sites, 100)]
    added = [site(i, overlay=True) for i in range(a.sites, a.sites + 50)]
    write_input(os.path.join(a.out, "overlay"), changed + added, [])
    write(os.path.join(a.out, "mixed-params.json"), {
        "sites": a.sites, "overlay_changed": len(changed), "overlay_added": len(added),
        "graph_ids": {"Site": G_SITE, "Parish": G_PARISH}, "collection": COLLECTION,
        "concepts": {key: concept_id(key) for key, *_ in PERIODS}})
    print("wrote %d sites, %d parishes; overlay %d changed + %d added"
          % (a.sites, len(parishes), len(changed), len(added)))


if __name__ == "__main__":
    main()
