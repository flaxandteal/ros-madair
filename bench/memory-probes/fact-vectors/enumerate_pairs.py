#!/usr/bin/env python3
"""enumerate_pairs.py : every value of the Hollowmere player head and of the six remembered layers
of the second Cairn session, one row per (record, tile, field, value), classified:

  concept  a concept or concept-list value            -> a (field, concept) pair: what this probe embeds
  link     a resource-instance(-list) value           -> a (field, linked record) pair: the value is a NAME
  literal  string, number, date, boolean, geometry    -> not categorical

Reads the head's `tiles_*.parquet` and the COPIES of the layers' memory directories made under
<data>/memory-probes/fact-vectors/layers/ (the runs themselves are never opened for writing).
Writes facts.jsonl (every row), pairs.json (distinct pairs with record counts, per source) and
prints the tables. Needs duckdb (any parquet reader would do).
"""
import os, sys, json, glob, shutil, collections
import duckdb
from common import OUT, HEAD, GRAPHS, RUNS, LAYERS

CONCEPT = {"concept", "concept-list"}
LINK = {"resource-instance", "resource-instance-list"}


def load_schema():
    graphs, nodes = {}, {}
    for f in sorted(glob.glob(os.path.join(GRAPHS, "*.json"))):
        g = json.load(open(f))
        g = g["graph"][0] if "graph" in g else g
        name = g["name"]["en"] if isinstance(g["name"], dict) else g["name"]
        root = next(n for n in g["nodes"] if n.get("istopnode"))
        graphs[g["graphid"]] = {"name": name, "class": root.get("ontologyclass")}
        for n in g["nodes"]:
            nodes[n["nodeid"]] = {"graph": g["graphid"], "model": name, "alias": n["alias"], "name": n["name"],
                                  "datatype": n["datatype"], "class": n.get("ontologyclass"),
                                  "property": n.get("parentproperty"), "nodegroup": n.get("nodegroup_id")}
    return graphs, nodes


def concept_labels(con):
    lab = {}
    for vid, cid, text, kind in con.sql(
            f"select value_id, concept_id, text, kind from '{HEAD}/concept_labels.parquet'").fetchall():
        if kind == "pref":
            lab[vid] = (cid, text)
            lab.setdefault(cid, (cid, text))
    return lab


def values(node, v, lab, names):
    """One tile value -> [(kind, value key, shown)]."""
    dt = node["datatype"]
    if v is None or v == "" or v == []:
        return []
    if dt in CONCEPT:
        out = []
        for x in (v if isinstance(v, list) else [v]):
            cid, text = lab.get(x, (x, "?" + str(x)))
            out.append(("concept", cid, text))
        return out
    if dt in LINK:
        out = []
        for x in (v if isinstance(v, list) else [v]):
            rid = x.get("resourceId") if isinstance(x, dict) else x
            out.append(("link", rid, names.get(rid, "?")))
        return out
    if dt == "string" and isinstance(v, dict):
        v = (v.get("en") or {}).get("value") if isinstance(v.get("en"), dict) else v.get("en")
        if not v:
            return []
    return [("literal", dt, v if isinstance(v, (str, int, float, bool)) else json.dumps(v)[:80])]


def main():
    os.makedirs(OUT, exist_ok=True)
    con = duckdb.connect()
    graphs, nodes = load_schema()
    lab = concept_labels(con)
    names, model_of = {}, {}
    base_tiles = []
    for gid in graphs:
        rf = os.path.join(HEAD, f"resources_{gid}.parquet")
        if not os.path.exists(rf):
            continue
        for rid, d in con.sql(f"select resource_id, descriptor from '{rf}'").fetchall():
            names[rid] = d
            model_of[rid] = gid
        for rid, ng, tid, data in con.sql(
                f"select resource_id, nodegroup_id, tileid, data from '{HEAD}/tiles_{gid}.parquet'").fetchall():
            base_tiles.append({"resource": rid, "graph": gid, "nodegroup": ng, "tile": tid, "data": json.loads(data)})

    # the layers: copy, then replay the journal (facts, minus the forgotten)
    layers = {}
    for label in LAYERS:
        src = os.path.join(RUNS, label, "memory")
        dst = os.path.join(OUT, "layers", label)
        if not os.path.exists(dst):
            shutil.copytree(src, dst)
        gen = open(os.path.join(dst, "current")).read().strip()
        compose = json.load(open(os.path.join(dst, gen, "manifest.json")))["compose"]
        live, lnames = {}, {}
        for line in open(os.path.join(dst, "journal.jsonl")):
            d = json.loads(line)
            if d["op"] == "forget":
                live.pop(d["tile_id"], None)
            elif d["op"] == "fact":
                live[d["tile_id"]] = d
                if d["header"].get("created"):
                    lnames.setdefault(d["resource_id"], d["header"]["name"])
                    model_of.setdefault(d["resource_id"], d["graph_id"])
        layers[label] = {"tiles": [{"resource": d["resource_id"], "graph": d["graph_id"], "nodegroup": d["nodegroup_id"],
                                    "tile": t, "data": d["data"]} for t, d in live.items()],
                         "single": set(compose["single_nodegroups"]), "names": lnames, "mode": compose["mode"]}

    def rows(tiles, source, extra_names):
        nm = dict(names); nm.update(extra_names)
        out = []
        for t in tiles:
            for nid, v in t["data"].items():
                if nid not in nodes:
                    continue                      # `__cache` and the like
                n = nodes[nid]
                for kind, key, shown in values(n, v, lab, nm):
                    out.append({"source": source, "record": t["resource"], "record_name": nm.get(t["resource"], "?"),
                                "model": graphs[t["graph"]]["name"], "tile": t["tile"], "node": nid, "field": n["alias"],
                                "datatype": n["datatype"], "kind": kind, "value": key, "shown": shown})
        return out

    facts = rows(base_tiles, "base", {})
    for label, L in layers.items():
        facts += rows(L["tiles"], label, L["names"])
        # What of the base this layer hides, so a composed view can be built: a base tile of the
        # same id (a fact marked `supersedes`), and the base tile of a single-valued group the layer sets.
        hid = {t["tile"] for t in L["tiles"]} & {t["tile"] for t in base_tiles}
        mine = {(t["resource"], t["nodegroup"]) for t in L["tiles"] if t["nodegroup"] in L["single"]}
        hid |= {t["tile"] for t in base_tiles if (t["resource"], t["nodegroup"]) in mine}
        L["hides"] = sorted(hid)
    with open(os.path.join(OUT, "facts.jsonl"), "w") as f:
        for r in facts:
            f.write(json.dumps(r, ensure_ascii=False) + "\n")

    # distinct pairs
    def pid(r):
        return f"{r['model']}.{r['field']}={r['shown']}"
    pairs = {}
    for r in facts:
        if r["kind"] != "concept":
            continue
        p = pairs.setdefault(pid(r), {"id": pid(r), "model": r["model"], "field": r["field"], "node": r["node"],
                                      "concept": r["value"], "label": r["shown"], "records": {}, "tiles": {}})
        p["records"].setdefault(r["source"], set()).add(r["record"])
        p["tiles"].setdefault(r["source"], set()).add(r["tile"])
    fields = {}
    for nid, n in nodes.items():
        if n["datatype"] in CONCEPT | LINK or n["datatype"] not in ("semantic",):
            fields[nid] = dict(n, model_class=graphs[n["graph"]]["class"])
    out = {"pairs": [dict(p, records={s: sorted(v) for s, v in p["records"].items()},
                          tiles={s: sorted(v) for s, v in p["tiles"].items()}) for p in sorted(pairs.values(), key=lambda p: p["id"])],
           "fields": fields, "graphs": graphs,
           "hides": {l: L["hides"] for l, L in layers.items()},
           "names": dict(names, **{k: v for L in layers.values() for k, v in L["names"].items()}),
           "record_model": {r: graphs[g]["name"] for r, g in model_of.items()}}
    json.dump(out, open(os.path.join(OUT, "pairs.json"), "w"), indent=1, ensure_ascii=False)

    # tables
    srcs = ["base"] + LAYERS
    print("records in the base head:", len(names), " concept fields in the schema:",
          sum(n["datatype"] in CONCEPT for n in nodes.values()), " concepts with a label:", len({c for c, _ in lab.values()}))
    print("\nvalues by kind (rows = one value in one tile):")
    print("%-14s %8s %8s %8s %8s | records with: concept link literal any" % ("source", "concept", "link", "literal", "all"))
    for s in srcs:
        c = collections.Counter(r["kind"] for r in facts if r["source"] == s)
        rec = {k: len({r["record"] for r in facts if r["source"] == s and r["kind"] == k}) for k in ("concept", "link", "literal")}
        print("%-14s %8d %8d %8d %8d | %d %d %d %d" % (s, c["concept"], c["link"], c["literal"], sum(c.values()),
              rec["concept"], rec["link"], rec["literal"], len({r["record"] for r in facts if r["source"] == s})))
    print("\ndistinct (field, concept) pairs: all sources %d; base %d; " % (len(pairs), sum("base" in p["records"] for p in pairs.values()))
          + "; ".join("%s %d (new %d)" % (l, sum(l in p["records"] for p in pairs.values()),
                                           sum(l in p["records"] and "base" not in p["records"] for p in pairs.values())) for l in LAYERS))
    print("\npair, records in base, then in each layer:")
    for p in sorted(pairs.values(), key=lambda p: p["id"]):
        print("  %-48s %3d  %s" % (p["id"], len(p["records"].get("base", ())), " ".join("%d" % len(p["records"].get(l, ())) for l in LAYERS)))


if __name__ == "__main__":
    main()
