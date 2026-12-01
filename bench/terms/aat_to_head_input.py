#!/usr/bin/env python3
"""Turn the AAT extract into an emitter input directory whose head carries
alternative labels and scope notes in `concept_labels.parquet`.

Input : bench/terms/data/aat_materials_colors.jsonl.gz (see extract_aat.py;
        Getty AAT, Open Data Commons Attribution License 1.0).
Output: <out>/
          reference_data/collections/aat_<root>.json   one collection per root
          graphs/object.json                           one model, two concept fields
          resources/object/objects.json                N synthetic records

The collections are written as alizarin's **SkosCollection JSON**
(`{id, prefLabels: {en: {id, value}}, concepts: {<top id>: {id, uri,
prefLabels: {en: {id, value}}, altLabels: {en: [{id, value}]},
scopeNotes: {en: [{id, value}]}, children: [...]}}}`), the form alizarin's SKOS
loading reads (alternative labels and scope notes from 2.0.0-alpha.153). The
hierarchy is nested: each concept sits under its parent.

(Until the emitter's own loader for it was retired, this script wrote the
RdmCollection JSON form, `{id, name, concepts: [{.., broader}]}`, and was called
aat_to_rdm_head_input.py. The head is the same but for one thing: a collection's
own label now has a language, `en`, where the bare `name` had none.)

Concept ids are the AAT numeric ids. Each English preferred label gets a
deterministic value id (uuid5), which is what the synthetic tiles store.
The AAT qualifier ("gold (metal)" vs "gold (colour)") has no field in the
collection form and is not carried.

The records are a function of this code (no RNG): record i takes 1-3
materials and, two times in three, a colour, by fixed arithmetic.

Then:
  ros-madair-emit <out> <head_dir> --base-uri https://example.org/

Run with `python3 -I`.
"""
import gzip, json, os, sys, uuid

NS = uuid.UUID("6f1b0f0e-7a0b-4c53-9d53-3a1b1f6f0a01")
GRAPH = "aa700000-0000-4000-8000-000000000001"
ROOT = "aa700000-0000-4000-8000-000000000002"
NG_MATERIAL = "aa700000-0000-4000-8000-0000000000a1"
N_MATERIAL = "aa700000-0000-4000-8000-0000000000a2"
NG_COLOUR = "aa700000-0000-4000-8000-0000000000b1"
N_COLOUR = "aa700000-0000-4000-8000-0000000000b2"


def collection_id(root):
    return str(uuid.uuid5(NS, "collection/" + root))


def value_id(concept_id):
    return str(uuid.uuid5(NS, "value/" + concept_id + "/en"))


def main(src, out, n_records):
    with gzip.open(src, "rt", encoding="utf-8") as f:
        rows = [json.loads(line) for line in f]
    by_root = {}
    for r in rows:
        by_root.setdefault(r["root"], []).append(r)

    cdir = os.path.join(out, "reference_data", "collections")
    os.makedirs(cdir, exist_ok=True)
    stats = {}
    for root, members in sorted(by_root.items()):
        ids = {m["id"] for m in members}
        concepts, children = {}, {}
        for m in sorted(members, key=lambda m: m["id"]):
            c = {
                "id": m["id"],
                "uri": "http://vocab.getty.edu/aat/" + m["id"],
                "prefLabels": {"en": {"id": value_id(m["id"]), "value": m["label"]}},
                "source": None, "sortOrder": None, "children": None,
            }
            alts = [a for a in (m.get("alt") or []) if a]
            if alts:
                c["altLabels"] = {"en": [{"id": "", "value": a} for a in alts]}
            if m.get("note"):
                c["scopeNotes"] = {"en": [{"id": "", "value": m["note"]}]}
            concepts[m["id"]] = c
            if m.get("parent") in ids:
                children.setdefault(m["parent"], []).append(m["id"])
        # Nest: every concept under its parent (the extract gives each one parent).
        for parent, kids in children.items():
            concepts[parent]["children"] = [concepts[k] for k in kids]
        nested = {k for kids in children.values() for k in kids}
        tops = {cid: c for cid, c in concepts.items() if cid not in nested}
        with open(os.path.join(cdir, "aat_%s.json" % root.lower()), "w", encoding="utf-8") as f:
            json.dump({"id": collection_id(root),
                       "prefLabels": {"en": {"id": "", "value": root}},
                       "concepts": tops}, f, ensure_ascii=False, sort_keys=True)
        stats[root] = {
            "collection_id": collection_id(root),
            "concepts": len(concepts),
            "alt_labels": sum(len(c.get("altLabels", {}).get("en", [])) for c in concepts.values()),
            "scope_notes": sum(1 for c in concepts.values() if "scopeNotes" in c),
        }

    def node(nid, ng, alias, datatype, coll):
        return {"nodeid": nid, "nodegroup_id": ng, "name": alias, "alias": alias,
                "datatype": datatype, "graph_id": GRAPH, "istopnode": False,
                "is_collector": True, "isrequired": False, "issearchable": True,
                "exportable": False, "sortorder": 0, "config": {"rdmCollection": coll}}
    root_node = {"nodeid": ROOT, "name": "Object", "alias": "object", "datatype": "semantic",
                 "graph_id": GRAPH, "istopnode": True}
    graph = {"graph": [{
        "graphid": GRAPH, "name": "Object", "root": root_node,
        "nodes": [root_node,
                  node(N_MATERIAL, NG_MATERIAL, "material", "concept-list",
                       collection_id("Materials")),
                  node(N_COLOUR, NG_COLOUR, "colour", "concept", collection_id("Colors"))],
        "nodegroups": [
            {"nodegroupid": NG_MATERIAL, "cardinality": "1", "parentnodegroup_id": None},
            {"nodegroupid": NG_COLOUR, "cardinality": "1", "parentnodegroup_id": None}],
        "edges": [
            {"edgeid": "e1", "domainnode_id": ROOT, "rangenode_id": N_MATERIAL, "graph_id": GRAPH},
            {"edgeid": "e2", "domainnode_id": ROOT, "rangenode_id": N_COLOUR, "graph_id": GRAPH}],
    }]}
    os.makedirs(os.path.join(out, "graphs"), exist_ok=True)
    with open(os.path.join(out, "graphs", "object.json"), "w") as f:
        json.dump(graph, f)

    # Only real concepts are used on records (not guide terms / hierarchy nodes).
    materials = sorted(m["id"] for m in by_root.get("Materials", []) if m["kind"] == "Concept")
    colours = sorted(m["id"] for m in by_root.get("Colors", []) if m["kind"] == "Concept")
    label = {m["id"]: m["label"] for m in rows}
    resources = []
    for i in range(n_records):
        rid = "aa710000-0000-4000-8000-%012x" % i
        mats = [materials[(i * 7919 + k * 104729) % len(materials)] for k in range(1 + i % 3)]
        name = "Object %d (%s)" % (i, label[mats[0]])
        tiles = [{"tileid": "aa720000-0000-4000-8000-%012x" % i, "nodegroup_id": NG_MATERIAL,
                  "parenttile_id": None, "resourceinstance_id": rid, "sortorder": 0,
                  "provisionaledits": None,
                  "data": {N_MATERIAL: [value_id(m) for m in mats]}}]
        if i % 3 != 0 and colours:
            col = colours[(i * 31) % len(colours)]
            tiles.append({"tileid": "aa730000-0000-4000-8000-%012x" % i,
                          "nodegroup_id": NG_COLOUR, "parenttile_id": None,
                          "resourceinstance_id": rid, "sortorder": 0, "provisionaledits": None,
                          "data": {N_COLOUR: value_id(col)}})
        resources.append({
            "resourceinstance": {"resourceinstanceid": rid, "graph_id": GRAPH, "name": name,
                                 "legacyid": None,
                                 "descriptors": {"en": {"name": name, "description": "",
                                                        "map_popup": ""}}},
            "tiles": tiles})
    rdir = os.path.join(out, "resources", "object")
    os.makedirs(rdir, exist_ok=True)
    with open(os.path.join(rdir, "objects.json"), "w") as f:
        json.dump({"business_data": {"resources": resources}}, f)

    stats["records"] = n_records
    stats["graph_id"] = GRAPH
    stats["nodes"] = {"material": N_MATERIAL, "colour": N_COLOUR}
    json.dump(stats, sys.stdout, indent=2)
    print()


if __name__ == "__main__":
    if len(sys.argv) < 3:
        sys.exit("usage: aat_to_head_input.py <aat_materials_colors.jsonl.gz> <out_dir> [records=2000]")
    main(sys.argv[1], sys.argv[2], int(sys.argv[3]) if len(sys.argv) > 3 else 2000)
